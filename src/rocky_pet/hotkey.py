"""System-wide show/hide hotkey.

`GlobalHotkeyManager` turns a Qt key-sequence string -- what
`QKeySequence.toString()` produces and the settings file stores, e.g.
``"Ctrl+Shift+R"`` -- into an OS-level hotkey, and emits `triggered` on the GUI
thread whenever it is pressed, even while Rocky has no keyboard focus.

Backends:

* Windows: user32 ``RegisterHotKey`` plus a Qt native event filter that watches
  for ``WM_HOTKEY``. Pure ctypes, so it works inside the PyInstaller build with
  no extra packages.
* X11 / macOS: the optional ``pynput`` package, when it is installed.
* Anything else (Wayland, headless, CI): `register()` returns False with a
  readable `last_error`. Nothing here raises.
"""

import ctypes
import importlib
import itertools
import logging
import os
import sys
from collections.abc import Callable, Mapping
from ctypes import wintypes
from functools import partial
from typing import NamedTuple, Protocol

from PyQt6.QtCore import QAbstractNativeEventFilter, QCoreApplication, QObject, Qt, pyqtSignal

log = logging.getLogger(__name__)

MOD_ALT = 0x0001
MOD_CONTROL = 0x0002
MOD_SHIFT = 0x0004
MOD_WIN = 0x0008
MOD_NOREPEAT = 0x4000
WM_HOTKEY = 0x0312
ERROR_HOTKEY_ALREADY_REGISTERED = 1409

# Qt 6 writes modifiers in this order: QKeySequence.toString() -> "Meta+Ctrl+Alt+Shift+R".
_MODIFIER_ORDER = ("meta", "ctrl", "alt", "shift")
_MODIFIER_DISPLAY = {"meta": "Meta", "ctrl": "Ctrl", "alt": "Alt", "shift": "Shift"}
_MODIFIER_ALIASES = {
    "ctrl": "ctrl", "control": "ctrl",
    "shift": "shift",
    "alt": "alt",
    "meta": "meta", "win": "meta", "super": "meta",
}
_WIN32_MODIFIERS = {"ctrl": MOD_CONTROL, "shift": MOD_SHIFT, "alt": MOD_ALT, "meta": MOD_WIN}
_PYNPUT_MODIFIERS = {"meta": "<cmd>", "ctrl": "<ctrl>", "alt": "<alt>", "shift": "<shift>"}
# On macOS Qt's "Ctrl" is the Command key and "Meta" is the Control key.
_PYNPUT_MODIFIERS_MACOS = {**_PYNPUT_MODIFIERS, "ctrl": "<cmd>", "meta": "<ctrl>"}


class _Key(NamedTuple):
    display: str          # Qt's portable name, as QKeySequence.toString() writes it
    vk: int               # Win32 virtual-key code
    pynput: str | None    # pynput hotkey token; None if pynput cannot express the key


def _build_key_table() -> dict[str, _Key]:
    keys = {c: _Key(c.upper(), ord(c.upper()), c) for c in "abcdefghijklmnopqrstuvwxyz"}
    keys.update({d: _Key(d, ord(d), d) for d in "0123456789"})
    keys.update({
        f"f{n}": _Key(f"F{n}", 0x6F + n, f"<f{n}>" if n <= 20 else None) for n in range(1, 25)
    })
    keys.update({
        "space": _Key("Space", 0x20, "<space>"),
        "tab": _Key("Tab", 0x09, "<tab>"),
        "return": _Key("Return", 0x0D, "<enter>"),
        "enter": _Key("Enter", 0x0D, "<enter>"),
        "escape": _Key("Esc", 0x1B, "<esc>"),
        "backspace": _Key("Backspace", 0x08, "<backspace>"),
        "insert": _Key("Ins", 0x2D, "<insert>"),
        "delete": _Key("Del", 0x2E, "<delete>"),
        "home": _Key("Home", 0x24, "<home>"),
        "end": _Key("End", 0x23, "<end>"),
        "pageup": _Key("PgUp", 0x21, "<page_up>"),
        "pagedown": _Key("PgDown", 0x22, "<page_down>"),
        "left": _Key("Left", 0x25, "<left>"),
        "up": _Key("Up", 0x26, "<up>"),
        "right": _Key("Right", 0x27, "<right>"),
        "down": _Key("Down", 0x28, "<down>"),
        "print": _Key("Print", 0x2C, "<print_screen>"),
        "pause": _Key("Pause", 0x13, "<pause>"),
    })
    return keys


_KEYS = _build_key_table()
_KEY_ALIASES = {"esc": "escape", "del": "delete", "ins": "insert", "pgup": "pageup", "pgdown": "pagedown"}
_FUNCTION_KEYS = frozenset(f"f{n}" for n in range(1, 25))


# --------------------------------------------------------------------------- #
# Parsing and conversion
# --------------------------------------------------------------------------- #

def parse_hotkey(sequence: str) -> tuple[set[str], str]:
    """Split a Qt key-sequence string into ``({modifiers}, key)``.

    Case and whitespace are ignored. Modifiers come back as ``ctrl``, ``shift``,
    ``alt`` and ``meta``; the key as a lowercase id such as ``r``, ``1``,
    ``f12``, ``space`` or ``escape``. Raises ValueError for an empty or
    malformed sequence, a missing or unsupported key, or a multi-chord
    sequence such as ``"Ctrl+K, Ctrl+C"``.
    """
    if not isinstance(sequence, str):
        raise ValueError(f"a hotkey must be text, not {type(sequence).__name__}")
    text = sequence.strip()
    if not text:
        raise ValueError("the hotkey is empty")
    if ", " in text:
        raise ValueError(f"'{text}' is a multi-key sequence; use a single key combination")

    *modifier_parts, key_part = [part.strip().lower() for part in text.split("+")]
    modifiers = set()
    for part in modifier_parts:
        if part in _MODIFIER_ALIASES:
            modifiers.add(_MODIFIER_ALIASES[part])
        elif not part:
            raise ValueError(f"'{text}' has an empty part")
        elif _KEY_ALIASES.get(part, part) in _KEYS:
            raise ValueError(f"'{text}' must be modifiers followed by exactly one key")
        else:
            raise ValueError(f"'{text}' has an unknown modifier '{part}'")
    if not key_part:
        raise ValueError(f"'{text}' is missing a key")
    if key_part in _MODIFIER_ALIASES:
        raise ValueError(f"'{text}' has modifiers but no key")
    key = _KEY_ALIASES.get(key_part, key_part)
    if key not in _KEYS:
        raise ValueError(f"'{text}' uses an unsupported key '{key_part}'")
    return modifiers, key


def _format(modifiers: set[str], key: str) -> str:
    names = [_MODIFIER_DISPLAY[m] for m in _MODIFIER_ORDER if m in modifiers]
    return "+".join([*names, _KEYS[key].display])


def normalize_hotkey(sequence: str) -> str:
    """Return the canonical Qt spelling of a hotkey, e.g. "shift+ctrl+r" -> "Ctrl+Shift+R"."""
    return _format(*parse_hotkey(sequence))


def to_win32_hotkey(sequence: str, *, norepeat: bool = False) -> tuple[int, int]:
    """Return the ``(fsModifiers, vk)`` pair that ``RegisterHotKey`` expects.

    ``norepeat`` adds MOD_NOREPEAT, so holding the keys down fires only once.
    """
    modifiers, key = parse_hotkey(sequence)
    flags = MOD_NOREPEAT if norepeat else 0
    for modifier in modifiers:
        flags |= _WIN32_MODIFIERS[modifier]
    return flags, _KEYS[key].vk


def to_pynput_hotkey(sequence: str, *, platform: str | None = None) -> str:
    """Return the hotkey in pynput's ``GlobalHotKeys`` format, e.g. ``"<ctrl>+<shift>+r"``."""
    platform = sys.platform if platform is None else platform
    modifiers, key = parse_hotkey(sequence)
    token = _KEYS[key].pynput
    if token is None:
        raise ValueError(f"{_KEYS[key].display} cannot be used as a global hotkey on this platform")
    names = _PYNPUT_MODIFIERS_MACOS if platform == "darwin" else _PYNPUT_MODIFIERS
    return "+".join([*(names[m] for m in _MODIFIER_ORDER if m in modifiers), token])


def _refuse_typing_hijack(modifiers: set[str], key: str) -> None:
    # A global hotkey swallows its keys system-wide: a bare "R" or "Shift+R"
    # would stop the user typing that letter anywhere while Rocky runs.
    if not modifiers & {"ctrl", "alt", "meta"} and key not in _FUNCTION_KEYS:
        raise ValueError(
            f"{_format(modifiers, key)} would block normal typing; "
            "add Ctrl, Alt or Meta (only F1-F24 can be used on their own)"
        )


# --------------------------------------------------------------------------- #
# Backends
# --------------------------------------------------------------------------- #

class HotkeyError(RuntimeError):
    """The operating system refused or could not provide a global hotkey."""


class HotkeyBackend(Protocol):
    name: str

    def start(self, sequence: str, on_trigger: Callable[[], None]) -> None:
        """Grab ``sequence`` (canonical form) and call ``on_trigger`` from any thread when pressed."""

    def stop(self) -> None:
        """Release the hotkey. Safe to call when nothing is registered."""


# RegisterHotKey wants application ids in 0x0000-0xBFFF. One id per backend instance.
_hotkey_ids = itertools.count(0x0B0C)

# Qt keeps raw pointers to installed filters. Holding them here means a filter
# can only die through stop(), on the GUI thread, after it has been removed.
_installed_filters: set[QAbstractNativeEventFilter] = set()


class _WmHotkeyFilter(QAbstractNativeEventFilter):
    _EVENT_TYPE = b"windows_generic_MSG"

    def __init__(self, hotkey_id: int, on_trigger: Callable[[], None]):
        super().__init__()
        self._hotkey_id = hotkey_id
        self._on_trigger = on_trigger

    def nativeEventFilter(self, event_type, message):
        # This runs for every native message on the GUI thread, so it stays cheap.
        # It must never raise (PyQt turns that into qFatal, i.e. abort), and the
        # result must be 0, not None (sip crashes converting None to qintptr*).
        try:
            if message and bytes(event_type) == self._EVENT_TYPE:
                msg = wintypes.MSG.from_address(int(message))
                if msg.message == WM_HOTKEY and msg.wParam == self._hotkey_id:
                    self._on_trigger()
        except Exception:
            log.exception("Error while handling a global hotkey message")
        return False, 0


def _load_user32():
    # A private WinDLL (not the shared ctypes.windll) so our argtypes don't leak
    # to other code, and use_last_error so GetLastError survives the call.
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    user32.RegisterHotKey.argtypes = (wintypes.HWND, ctypes.c_int, wintypes.UINT, wintypes.UINT)
    user32.RegisterHotKey.restype = wintypes.BOOL
    user32.UnregisterHotKey.argtypes = (wintypes.HWND, ctypes.c_int)
    user32.UnregisterHotKey.restype = wintypes.BOOL
    return user32


class Win32HotkeyBackend:
    """RegisterHotKey on the GUI thread's message queue, observed via a native event filter.

    `start` must run on the thread that runs the Qt event loop: Windows posts
    WM_HOTKEY to the queue of the thread that registered the hotkey.
    """

    name = "win32"

    def __init__(self, user32=None, get_last_error: Callable[[], int] | None = None):
        if user32 is None:
            user32 = _load_user32()
            get_last_error = ctypes.get_last_error
        self._user32 = user32
        self._get_last_error = get_last_error or (lambda: 0)
        self._id = next(_hotkey_ids) % 0xC000
        self._registered = False
        self._filter: _WmHotkeyFilter | None = None

    def start(self, sequence: str, on_trigger: Callable[[], None]) -> None:
        app = QCoreApplication.instance()
        if app is None:
            raise HotkeyError("Global hotkeys need a running QApplication")
        modifiers, vk = to_win32_hotkey(sequence, norepeat=True)
        if not self._user32.RegisterHotKey(None, self._id, modifiers, vk):
            code = self._get_last_error()
            if code == ERROR_HOTKEY_ALREADY_REGISTERED:
                raise HotkeyError(f"{sequence} is already in use by another application")
            raise HotkeyError(f"Windows refused to register {sequence} (error {code})")
        self._registered = True
        self._filter = _WmHotkeyFilter(self._id, on_trigger)
        _installed_filters.add(self._filter)
        app.installNativeEventFilter(self._filter)

    def stop(self) -> None:
        if self._filter is not None:
            app = QCoreApplication.instance()
            if app is not None:
                app.removeNativeEventFilter(self._filter)
            _installed_filters.discard(self._filter)
            self._filter = None
        if self._registered:
            self._registered = False
            if not self._user32.UnregisterHotKey(None, self._id):
                log.warning("UnregisterHotKey failed (error %s)", self._get_last_error())


class PynputHotkeyBackend:
    """pynput's GlobalHotKeys listener thread (X11 and macOS)."""

    name = "pynput"

    def __init__(self, keyboard, platform: str | None = None):
        self._keyboard = keyboard    # the pynput.keyboard module
        self._platform = sys.platform if platform is None else platform
        self._listener = None

    def start(self, sequence: str, on_trigger: Callable[[], None]) -> None:
        combo = to_pynput_hotkey(sequence, platform=self._platform)
        listener = self._keyboard.GlobalHotKeys({combo: on_trigger})
        listener.start()
        self._listener = listener

    def stop(self) -> None:
        listener, self._listener = self._listener, None
        if listener is not None:
            listener.stop()


def _load_pynput_keyboard():
    # Imported by name so PyInstaller never tries to bundle it into the Windows build.
    return importlib.import_module("pynput.keyboard")


def select_backend(
    platform: str | None = None, environ: Mapping[str, str] | None = None
) -> tuple[HotkeyBackend | None, str | None]:
    """Pick the hotkey backend for this platform: ``(backend, None)`` or ``(None, reason)``."""
    platform = sys.platform if platform is None else platform
    environ = os.environ if environ is None else environ

    if platform == "win32":
        try:
            return Win32HotkeyBackend(), None
        except Exception as exc:
            return None, f"Could not load user32 for global hotkeys: {exc}"

    if platform.startswith("linux") or "bsd" in platform:
        if environ.get("WAYLAND_DISPLAY") or environ.get("XDG_SESSION_TYPE", "").lower() == "wayland":
            return None, (
                "Global hotkeys are not available on Wayland; "
                "bind a shortcut in your desktop's keyboard settings instead"
            )
        if not environ.get("DISPLAY"):
            return None, "Global hotkeys need an X11 display (DISPLAY is not set)"

    try:
        keyboard = _load_pynput_keyboard()
    except ImportError:
        return None, "Global hotkeys require Windows, or the optional 'pynput' package on X11/macOS"
    except Exception as exc:
        return None, f"Global hotkeys are unavailable: pynput failed to start ({exc})"
    return PynputHotkeyBackend(keyboard, platform=platform), None


# --------------------------------------------------------------------------- #
# Manager
# --------------------------------------------------------------------------- #

class GlobalHotkeyManager(QObject):
    """Owns one global hotkey and emits `triggered` on the GUI thread when it is pressed.

    `register()` never raises: it returns False and sets `last_error` instead.
    Presses are delivered through the Qt event loop, never from inside the OS
    message hook or a listener thread, and a press that arrives after
    `unregister()` (or a re-register) is dropped.
    """

    triggered = pyqtSignal()
    _pressed = pyqtSignal(int)  # from any thread; carries the registration generation

    def __init__(
        self,
        parent: QObject | None = None,
        *,
        backend: HotkeyBackend | None = None,
        platform: str | None = None,
        environ: Mapping[str, str] | None = None,
    ):
        super().__init__(parent)
        reason = None
        if backend is None:
            backend, reason = select_backend(platform, environ)
        self._backend = backend
        self._unavailable_reason = reason
        self._current_hotkey: str | None = None
        self._last_error: str | None = None
        self._generation = 0
        self._pressed.connect(self._deliver, Qt.ConnectionType.QueuedConnection)
        if backend is not None:
            # If a Qt parent deletes us, release the OS hotkey and native filter too.
            self.destroyed.connect(backend.stop)

    @property
    def current_hotkey(self) -> str | None:
        """The registered hotkey in canonical Qt form, or None."""
        return self._current_hotkey

    @property
    def last_error(self) -> str | None:
        """Why the last `register()` failed, or None if it succeeded."""
        return self._last_error

    @property
    def backend_name(self) -> str | None:
        """``"win32"``, ``"pynput"``, or None when global hotkeys are unavailable."""
        return self._backend.name if self._backend is not None else None

    def register(self, hotkey: str) -> bool:
        """Replace any active hotkey with ``hotkey``. On failure nothing stays registered."""
        self.unregister()
        try:
            modifiers, key = parse_hotkey(hotkey)
            _refuse_typing_hijack(modifiers, key)
            canonical = _format(modifiers, key)
            if self._backend is None:
                raise HotkeyError(self._unavailable_reason or "Global hotkeys are not supported here")
            self._backend.start(canonical, partial(self._pressed.emit, self._generation))
        except (ValueError, HotkeyError) as exc:
            return self._fail(str(exc))
        except Exception as exc:
            log.exception("Registering global hotkey %r failed", hotkey)
            return self._fail(f"Could not register {hotkey}: {exc}")
        self._current_hotkey = canonical
        self._last_error = None
        return True

    def unregister(self) -> None:
        """Release the hotkey and its native filter or listener. Safe to call repeatedly."""
        self._generation += 1
        self._current_hotkey = None
        if self._backend is not None:
            try:
                self._backend.stop()
            except Exception:
                log.exception("Releasing the global hotkey failed")

    def _fail(self, message: str) -> bool:
        self.unregister()  # roll back anything a backend half-did
        self._last_error = message
        return False

    def _deliver(self, generation: int) -> None:
        if generation == self._generation:
            self.triggered.emit()
