import ctypes
import sys
import threading
import types
from ctypes import wintypes

import pytest
from PyQt6 import sip
from PyQt6.QtCore import QAbstractEventDispatcher, Qt
from PyQt6.QtGui import QKeySequence
from PyQt6.QtTest import QTest
from PyQt6.QtWidgets import QKeySequenceEdit, QPushButton

from rocky_pet import hotkey
from rocky_pet.hotkey import (
    GlobalHotkeyManager,
    PynputHotkeyBackend,
    Win32HotkeyBackend,
    normalize_hotkey,
    parse_hotkey,
    select_backend,
    to_pynput_hotkey,
    to_win32_hotkey,
)
from rocky_pet.tray import SettingsDialog, TrayManager

WM_HOTKEY = 0x0312
WM_KEYDOWN = 0x0100
ERROR_HOTKEY_ALREADY_REGISTERED = 1409
ERROR_HOTKEY_NOT_REGISTERED = 1419


# --------------------------------------------------------------------------- #
# Test doubles
# --------------------------------------------------------------------------- #

class FakeUser32:
    """Stands in for user32.dll: behaves like the OS hotkey table."""

    def __init__(self, taken=()):
        self.taken = set(taken)       # (modifiers, vk) owned by "another app"
        self.active = {}              # id -> (modifiers, vk)
        self.calls = []
        self.last_error = 0

    def RegisterHotKey(self, hwnd, hotkey_id, modifiers, vk):
        self.calls.append(("register", hwnd, hotkey_id, modifiers, vk))
        if (modifiers & ~0x4000, vk) in self.taken:
            self.last_error = ERROR_HOTKEY_ALREADY_REGISTERED
            return 0
        self.active[hotkey_id] = (modifiers, vk)
        return 1

    def UnregisterHotKey(self, hwnd, hotkey_id):
        self.calls.append(("unregister", hwnd, hotkey_id))
        if self.active.pop(hotkey_id, None) is None:
            self.last_error = ERROR_HOTKEY_NOT_REGISTERED
            return 0
        return 1


class FakeGlobalHotKeys:
    """Mirrors pynput.keyboard.GlobalHotKeys: a listener thread with start/stop."""

    instances = []

    def __init__(self, hotkeys, *args, **kwargs):
        self.hotkeys = dict(hotkeys)
        self.running = False
        self.stopped = False
        FakeGlobalHotKeys.instances.append(self)

    def start(self):
        self.running = True

    def stop(self):
        self.running = False
        self.stopped = True

    def join(self, timeout=None):
        pass


class ExplodingGlobalHotKeys(FakeGlobalHotKeys):
    def start(self):
        raise OSError("failed to connect to X server")


@pytest.fixture
def managers(qapp):
    """Create managers that are always unregistered (native filters removed) at teardown."""
    created = []

    def make(**kwargs):
        mgr = GlobalHotkeyManager(**kwargs)
        created.append(mgr)
        return mgr

    yield make
    for mgr in created:
        if not sip.isdeleted(mgr):
            mgr.unregister()


@pytest.fixture
def win32(managers):
    """A manager wired to the real Win32 backend logic over a fake user32."""
    user32 = FakeUser32()
    backend = Win32HotkeyBackend(user32=user32, get_last_error=lambda: user32.last_error)
    mgr = managers(backend=backend)
    return types.SimpleNamespace(mgr=mgr, user32=user32)


@pytest.fixture
def pynput_kb():
    FakeGlobalHotKeys.instances = []
    return types.SimpleNamespace(GlobalHotKeys=FakeGlobalHotKeys)


def _spy(signal):
    hits = []
    signal.connect(lambda: hits.append(threading.current_thread() is threading.main_thread()))
    return hits


def _dispatch_native(message, wparam, event_type=b"windows_generic_MSG"):
    """Push a Windows MSG through Qt's real native-event-filter dispatch."""
    msg = wintypes.MSG(None, message, wparam, 0)
    dispatcher = QAbstractEventDispatcher.instance()
    return dispatcher.filterNativeEvent(event_type, sip.voidptr(ctypes.addressof(msg)))


def _registered_id(user32):
    (hotkey_id,) = user32.active.keys()
    return hotkey_id


def _tokens(combo):
    return set(combo.split("+"))


# --------------------------------------------------------------------------- #
# parse_hotkey
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("sequence, mods, key", [
    ("Ctrl+Shift+R", {"ctrl", "shift"}, "r"),
    ("Alt+F1", {"alt"}, "f1"),
    ("Alt+F12", {"alt"}, "f12"),
    ("Meta+Space", {"meta"}, "space"),
    ("Meta+Shift+Space", {"meta", "shift"}, "space"),
    ("Ctrl+1", {"ctrl"}, "1"),
    ("  ctrl + SHIFT + r ", {"ctrl", "shift"}, "r"),
    ("ctrl+shift+R", {"ctrl", "shift"}, "r"),
    ("Meta+Ctrl+Alt+Shift+Z", {"meta", "ctrl", "alt", "shift"}, "z"),
    ("Control+Win+A", {"ctrl", "meta"}, "a"),
    ("Super+Tab", {"meta"}, "tab"),
    ("F5", set(), "f5"),
    # Qt's own spellings (QKeySequence.toString) and their long forms
    ("Ctrl+Esc", {"ctrl"}, "escape"),
    ("Ctrl+Escape", {"ctrl"}, "escape"),
    ("Ctrl+Del", {"ctrl"}, "delete"),
    ("Ctrl+PgUp", {"ctrl"}, "pageup"),
    ("Ctrl+PgDown", {"ctrl"}, "pagedown"),
    ("Ctrl+Return", {"ctrl"}, "return"),
    ("Ctrl+Enter", {"ctrl"}, "enter"),
    ("Alt+Left", {"alt"}, "left"),
])
def test_parse_hotkey_valid(sequence, mods, key):
    assert parse_hotkey(sequence) == (mods, key)


def test_parse_hotkey_returns_a_set_of_modifiers():
    mods, _ = parse_hotkey("Ctrl+Shift+R")
    assert isinstance(mods, set)


@pytest.mark.parametrize("sequence", [
    "",
    "   ",
    "Ctrl+",
    "+R",
    "Ctrl+InvalidKeyName",
    "Ctrl+Shift",             # modifiers only, no key
    "Ctrl+A+B",               # two keys
    "R+Ctrl",                 # key before modifier
    "Ctrl+K, Ctrl+C",         # multi-chord sequence from QKeySequenceEdit
    "Ctrl++",                 # punctuation keys are not supported
    "Ctrl+,",
    "Ctrl+Shift+!",
    "Hyper+R",                # unknown modifier
    None,
    42,
])
def test_parse_hotkey_invalid_raises_value_error(sequence):
    with pytest.raises(ValueError):
        parse_hotkey(sequence)


# --------------------------------------------------------------------------- #
# normalize_hotkey
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("sequence, expected", [
    ("shift+ctrl+r", "Ctrl+Shift+R"),
    ("  ctrl + alt + escape ", "Ctrl+Alt+Esc"),
    ("alt+pageup", "Alt+PgUp"),
    ("win+space", "Meta+Space"),
    ("shift+alt+ctrl+meta+f1", "Meta+Ctrl+Alt+Shift+F1"),
])
def test_normalize_hotkey_produces_qt_canonical_text(sequence, expected):
    assert normalize_hotkey(sequence) == expected


@pytest.mark.parametrize("key", [
    Qt.Key.Key_R, Qt.Key.Key_5, Qt.Key.Key_F12, Qt.Key.Key_Space, Qt.Key.Key_Escape,
    Qt.Key.Key_Delete, Qt.Key.Key_PageDown, Qt.Key.Key_Return, Qt.Key.Key_Left,
])
def test_normalize_round_trips_qkeysequence_text(qapp, key):
    mods = Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.ShiftModifier
    text = QKeySequence(mods.value | key.value).toString()
    assert normalize_hotkey(text) == text
    assert QKeySequence(normalize_hotkey(text.lower())).toString() == text


# --------------------------------------------------------------------------- #
# to_win32_hotkey
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("sequence, expected", [
    ("Ctrl+Shift+R", (0x0006, 0x52)),
    ("Alt+F1", (0x0001, 0x70)),
    ("Alt+F12", (0x0001, 0x7B)),
    ("Meta+Space", (0x0008, 0x20)),
    ("Meta+Shift+Space", (0x000C, 0x20)),
    ("Ctrl+1", (0x0002, 0x31)),
    ("Ctrl+Alt+Shift+Meta+A", (0x000F, 0x41)),
    ("F9", (0x0000, 0x78)),
])
def test_to_win32_hotkey_modifiers_and_vk(sequence, expected):
    assert to_win32_hotkey(sequence) == expected


def test_to_win32_hotkey_norepeat_adds_flag():
    assert to_win32_hotkey("Ctrl+Shift+R", norepeat=True) == (0x4006, 0x52)


@pytest.mark.parametrize("letter, vk", [(chr(ord("A") + i), 0x41 + i) for i in range(26)])
def test_to_win32_hotkey_letters(letter, vk):
    assert to_win32_hotkey(f"Ctrl+{letter}") == (0x0002, vk)
    assert to_win32_hotkey(f"Ctrl+{letter.lower()}") == (0x0002, vk)


@pytest.mark.parametrize("digit, vk", [(str(i), 0x30 + i) for i in range(10)])
def test_to_win32_hotkey_digits(digit, vk):
    assert to_win32_hotkey(f"Alt+{digit}") == (0x0001, vk)


@pytest.mark.parametrize("n, vk", [(n, 0x70 + n - 1) for n in range(1, 25)])
def test_to_win32_hotkey_function_keys(n, vk):
    assert to_win32_hotkey(f"Ctrl+F{n}") == (0x0002, vk)


@pytest.mark.parametrize("key, vk", [
    ("Space", 0x20), ("Tab", 0x09), ("Return", 0x0D), ("Enter", 0x0D),
    ("Esc", 0x1B), ("Escape", 0x1B), ("Backspace", 0x08),
    ("Left", 0x25), ("Up", 0x26), ("Right", 0x27), ("Down", 0x28),
    ("Ins", 0x2D), ("Del", 0x2E), ("Home", 0x24), ("End", 0x23),
    ("PgUp", 0x21), ("PgDown", 0x22), ("Print", 0x2C), ("Pause", 0x13),
])
def test_to_win32_hotkey_named_keys(key, vk):
    assert to_win32_hotkey(f"Ctrl+{key}") == (0x0002, vk)


def test_to_win32_hotkey_invalid_raises():
    with pytest.raises(ValueError):
        to_win32_hotkey("Ctrl+Nope")


# --------------------------------------------------------------------------- #
# to_pynput_hotkey
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("sequence, platform, expected", [
    ("Ctrl+Shift+R", "linux", {"<ctrl>", "<shift>", "r"}),
    ("Alt+Space", "linux", {"<alt>", "<space>"}),
    ("Meta+F1", "linux", {"<cmd>", "<f1>"}),
    ("Ctrl+Return", "linux", {"<ctrl>", "<enter>"}),
    ("Ctrl+Esc", "linux", {"<ctrl>", "<esc>"}),
    ("Ctrl+PgDown", "linux", {"<ctrl>", "<page_down>"}),
    ("Ctrl+7", "linux", {"<ctrl>", "7"}),
    # Qt swaps Ctrl/Meta on macOS: "Ctrl" is the Command key there.
    ("Ctrl+Shift+R", "darwin", {"<cmd>", "<shift>", "r"}),
    ("Meta+R", "darwin", {"<ctrl>", "r"}),
])
def test_to_pynput_hotkey(sequence, platform, expected):
    assert _tokens(to_pynput_hotkey(sequence, platform=platform)) == expected


def test_to_pynput_hotkey_rejects_keys_pynput_lacks():
    with pytest.raises(ValueError):
        to_pynput_hotkey("Ctrl+F24", platform="linux")


# --------------------------------------------------------------------------- #
# GlobalHotkeyManager + Win32 backend (fake user32, real Qt dispatch)
# --------------------------------------------------------------------------- #

def test_win32_register_success(win32):
    assert win32.mgr.register("shift+ctrl+r") is True
    assert win32.mgr.current_hotkey == "Ctrl+Shift+R"
    assert win32.mgr.last_error is None
    assert win32.mgr.backend_name == "win32"
    # Thread-queue hotkey (hwnd NULL), MOD_NOREPEAT so holding the keys doesn't spam toggles.
    (call,) = win32.user32.calls
    assert call[0] == "register" and call[1] is None
    assert call[3:] == (0x4006, 0x52)
    assert 0 <= call[2] <= 0xBFFF


def test_win32_reregister_replaces_previous_hotkey(win32):
    win32.mgr.register("Ctrl+Shift+R")
    first_id = _registered_id(win32.user32)
    assert win32.mgr.register("Alt+F1") is True
    assert win32.mgr.current_hotkey == "Alt+F1"
    assert list(win32.user32.active.values()) == [(0x4001, 0x70)]
    kinds = [c[0] for c in win32.user32.calls]
    assert kinds == ["register", "unregister", "register"]
    assert win32.user32.calls[1][2] == first_id


def test_win32_unregister_releases_hotkey_and_is_idempotent(win32):
    win32.mgr.register("Ctrl+Shift+R")
    win32.mgr.unregister()
    win32.mgr.unregister()
    assert win32.user32.active == {}
    assert [c[0] for c in win32.user32.calls] == ["register", "unregister"]
    assert win32.mgr.current_hotkey is None


def test_win32_registration_failure_returns_false_with_error(managers):
    user32 = FakeUser32(taken={(0x0006, 0x52)})
    mgr = managers(backend=Win32HotkeyBackend(user32=user32, get_last_error=lambda: user32.last_error))
    assert mgr.register("Ctrl+Shift+R") is False
    assert mgr.current_hotkey is None
    assert "Ctrl+Shift+R" in mgr.last_error
    assert "already" in mgr.last_error.lower()


def test_win32_failed_reregister_leaves_nothing_registered(managers):
    user32 = FakeUser32(taken={(0x0001, 0x70)})
    mgr = managers(backend=Win32HotkeyBackend(user32=user32, get_last_error=lambda: user32.last_error))
    assert mgr.register("Ctrl+Shift+R") is True
    assert mgr.register("Alt+F1") is False
    assert user32.active == {}
    assert mgr.current_hotkey is None
    assert mgr.last_error


def test_last_error_clears_after_successful_register(win32):
    assert win32.mgr.register("Ctrl+") is False
    assert win32.mgr.last_error
    assert win32.mgr.register("Ctrl+Shift+R") is True
    assert win32.mgr.last_error is None


@pytest.mark.parametrize("bad", ["", "Ctrl+", "Ctrl+Nope", "Ctrl+K, Ctrl+C", None])
def test_invalid_hotkey_never_reaches_the_os(win32, bad):
    assert win32.mgr.register(bad) is False
    assert win32.mgr.last_error
    assert win32.user32.calls == []


@pytest.mark.parametrize("unsafe", ["R", "Shift+R", "Space", "Shift+Left", "Esc"])
def test_hotkeys_that_would_hijack_typing_are_refused(win32, unsafe):
    assert win32.mgr.register(unsafe) is False
    assert "Ctrl" in win32.mgr.last_error
    assert win32.user32.calls == []


@pytest.mark.parametrize("ok", ["F9", "Shift+F5", "Alt+R", "Meta+1"])
def test_function_keys_and_real_modifiers_are_allowed(win32, ok):
    assert win32.mgr.register(ok) is True


def test_wm_hotkey_emits_triggered_on_gui_thread(qapp, win32):
    hits = _spy(win32.mgr.triggered)
    win32.mgr.register("Ctrl+Shift+R")
    handled = _dispatch_native(WM_HOTKEY, _registered_id(win32.user32))
    assert handled == (False, None)  # we observe, we don't swallow
    qapp.processEvents()
    assert hits == [True]


def test_triggered_is_deferred_out_of_the_native_filter(qapp, win32):
    hits = _spy(win32.mgr.triggered)
    win32.mgr.register("Ctrl+Shift+R")
    _dispatch_native(WM_HOTKEY, _registered_id(win32.user32))
    assert hits == []  # slots never run re-entrantly inside the OS message pump
    qapp.processEvents()
    assert hits == [True]


@pytest.mark.parametrize("message, id_offset, event_type", [
    (WM_HOTKEY, 1, b"windows_generic_MSG"),          # someone else's hotkey id
    (WM_KEYDOWN, 0, b"windows_generic_MSG"),         # not a hotkey message
    (WM_HOTKEY, 0, b"xcb_generic_event_t"),          # not a Windows MSG at all
])
def test_unrelated_native_events_are_ignored(qapp, win32, message, id_offset, event_type):
    hits = _spy(win32.mgr.triggered)
    win32.mgr.register("Ctrl+Shift+R")
    _dispatch_native(message, _registered_id(win32.user32) + id_offset, event_type)
    qapp.processEvents()
    assert hits == []


def test_unregister_removes_native_filter(qapp, win32):
    hits = _spy(win32.mgr.triggered)
    win32.mgr.register("Ctrl+Shift+R")
    hotkey_id = _registered_id(win32.user32)
    win32.mgr.unregister()
    _dispatch_native(WM_HOTKEY, hotkey_id)
    qapp.processEvents()
    assert hits == []


def test_win32_backend_stop_detaches_filter_from_qt(qapp):
    # Checked at the backend level: the manager's generation guard would hide a leaked filter.
    user32 = FakeUser32()
    backend = Win32HotkeyBackend(user32=user32, get_last_error=lambda: user32.last_error)
    presses = []
    backend.start("Ctrl+Shift+R", lambda: presses.append(1))
    hotkey_id = _registered_id(user32)
    _dispatch_native(WM_HOTKEY, hotkey_id)
    backend.stop()
    _dispatch_native(WM_HOTKEY, hotkey_id)
    assert presses == [1]


def test_win32_filter_survives_a_failing_callback(qapp):
    # An exception escaping nativeEventFilter is qFatal() in PyQt: the whole app aborts.
    user32 = FakeUser32()
    backend = Win32HotkeyBackend(user32=user32, get_last_error=lambda: user32.last_error)
    calls = []

    def flaky():
        calls.append(1)
        if len(calls) == 1:
            raise RuntimeError("wrapped C/C++ object has been deleted")

    backend.start("Ctrl+Shift+R", flaky)
    try:
        hotkey_id = _registered_id(user32)
        assert _dispatch_native(WM_HOTKEY, hotkey_id) == (False, None)
        _dispatch_native(WM_HOTKEY, hotkey_id)
        assert calls == [1, 1]
    finally:
        backend.stop()


def test_backend_failing_midway_is_rolled_back(managers):
    class HalfFailingBackend:
        name = "half"
        held = False

        def start(self, sequence, on_trigger):
            self.held = True                      # e.g. OS hotkey grabbed...
            raise OSError("filter install failed")  # ...then the next step blew up

        def stop(self):
            self.held = False

    backend = HalfFailingBackend()
    mgr = managers(backend=backend)
    assert mgr.register("Ctrl+Shift+R") is False
    assert backend.held is False
    assert "filter install failed" in mgr.last_error


def test_hotkey_pressed_just_before_unregister_does_not_fire(qapp, win32):
    hits = _spy(win32.mgr.triggered)
    win32.mgr.register("Ctrl+Shift+R")
    _dispatch_native(WM_HOTKEY, _registered_id(win32.user32))
    win32.mgr.unregister()
    qapp.processEvents()
    assert hits == []


def test_stale_press_does_not_fire_for_replacement_hotkey(qapp, win32):
    hits = _spy(win32.mgr.triggered)
    win32.mgr.register("Ctrl+Shift+R")
    _dispatch_native(WM_HOTKEY, _registered_id(win32.user32))
    win32.mgr.register("Alt+F1")
    qapp.processEvents()
    assert hits == []


def test_deleting_manager_releases_hotkey_and_filter(qapp, win32):
    win32.mgr.register("Ctrl+Shift+R")
    hotkey_id = _registered_id(win32.user32)
    sip.delete(win32.mgr)  # e.g. its Qt parent was destroyed
    assert win32.user32.active == {}
    # A late WM_HOTKEY must not reach a dead QObject (would abort the process).
    assert _dispatch_native(WM_HOTKEY, hotkey_id) == (False, None)
    qapp.processEvents()


# --------------------------------------------------------------------------- #
# Backend selection / non-Windows fallback
# --------------------------------------------------------------------------- #

def test_select_backend_refuses_wayland():
    backend, reason = select_backend(platform="linux", environ={"WAYLAND_DISPLAY": "wayland-1", "DISPLAY": ":0"})
    assert backend is None
    assert "Wayland" in reason


def test_select_backend_needs_a_display_on_linux():
    backend, reason = select_backend(platform="linux", environ={})
    assert backend is None
    assert "DISPLAY" in reason


@pytest.mark.parametrize("platform, environ", [
    ("linux", {"DISPLAY": ":0"}),
    ("darwin", {}),
])
def test_select_backend_without_pynput(monkeypatch, platform, environ):
    monkeypatch.setitem(sys.modules, "pynput", None)  # force ImportError
    backend, reason = select_backend(platform=platform, environ=environ)
    assert backend is None
    assert "pynput" in reason


def test_select_backend_survives_pynput_import_crash(monkeypatch):
    def broken():
        raise RuntimeError("Xlib.error.DisplayConnectionError")
    monkeypatch.setattr(hotkey, "_load_pynput_keyboard", broken)
    backend, reason = select_backend(platform="linux", environ={"DISPLAY": ":0"})
    assert backend is None
    assert "pynput" in reason


def test_select_backend_uses_pynput_when_available(monkeypatch, pynput_kb):
    monkeypatch.setattr(hotkey, "_load_pynput_keyboard", lambda: pynput_kb)
    backend, reason = select_backend(platform="linux", environ={"DISPLAY": ":0"})
    assert isinstance(backend, PynputHotkeyBackend)
    assert reason is None


def test_select_backend_win32_without_user32_does_not_raise():
    # On a non-Windows test host user32 cannot load; that must degrade, not crash.
    if hasattr(ctypes, "WinDLL"):
        pytest.skip("real user32 is loadable here")
    backend, reason = select_backend(platform="win32", environ={})
    assert backend is None
    assert "user32" in reason


def test_manager_without_backend_degrades_gracefully(managers):
    mgr = managers(platform="linux", environ={"WAYLAND_DISPLAY": "wayland-1"})
    assert mgr.backend_name is None
    assert mgr.register("Ctrl+Shift+R") is False
    assert "Wayland" in mgr.last_error
    assert mgr.current_hotkey is None
    mgr.unregister()  # no-op, no exception


def test_manager_on_this_host_never_raises(managers):
    mgr = managers()
    result = mgr.register("Ctrl+Shift+R")
    assert isinstance(result, bool)
    if not result:
        assert isinstance(mgr.last_error, str) and mgr.last_error
    mgr.unregister()
    assert mgr.current_hotkey is None


# --------------------------------------------------------------------------- #
# pynput backend (fake pynput.keyboard module)
# --------------------------------------------------------------------------- #

def test_pynput_register_starts_listener(managers, pynput_kb):
    mgr = managers(backend=PynputHotkeyBackend(keyboard=pynput_kb, platform="linux"))
    assert mgr.register("Ctrl+Shift+R") is True
    assert mgr.backend_name == "pynput"
    (listener,) = FakeGlobalHotKeys.instances
    assert listener.running
    (combo,) = listener.hotkeys
    assert _tokens(combo) == {"<ctrl>", "<shift>", "r"}


def test_pynput_callback_from_listener_thread_emits_on_gui_thread(qapp, managers, pynput_kb):
    mgr = managers(backend=PynputHotkeyBackend(keyboard=pynput_kb, platform="linux"))
    hits = _spy(mgr.triggered)
    mgr.register("Ctrl+Shift+R")
    (callback,) = FakeGlobalHotKeys.instances[0].hotkeys.values()
    worker = threading.Thread(target=callback)
    worker.start()
    worker.join()
    qapp.processEvents()
    assert hits == [True]


def test_pynput_reregister_and_unregister_stop_listeners(managers, pynput_kb):
    mgr = managers(backend=PynputHotkeyBackend(keyboard=pynput_kb, platform="linux"))
    mgr.register("Ctrl+Shift+R")
    mgr.register("Alt+F1")
    first, second = FakeGlobalHotKeys.instances
    assert first.stopped and second.running
    mgr.unregister()
    assert second.stopped
    assert mgr.current_hotkey is None


def test_pynput_listener_start_failure_returns_false(managers):
    kb = types.SimpleNamespace(GlobalHotKeys=ExplodingGlobalHotKeys)
    mgr = managers(backend=PynputHotkeyBackend(keyboard=kb, platform="linux"))
    assert mgr.register("Ctrl+Shift+R") is False
    assert "X server" in mgr.last_error
    assert mgr.current_hotkey is None


def test_pynput_unsupported_key_returns_false(managers, pynput_kb):
    mgr = managers(backend=PynputHotkeyBackend(keyboard=pynput_kb, platform="linux"))
    assert mgr.register("Ctrl+F24") is False
    assert mgr.last_error
    assert FakeGlobalHotKeys.instances == []


# --------------------------------------------------------------------------- #
# Tray integration
# --------------------------------------------------------------------------- #

def _show_action(tray):
    return tray.contextMenu().actions()[0]


def test_tray_hotkey_hint_shows_and_clears(qapp):
    tray = TrayManager()
    native = QKeySequence("Ctrl+Shift+R").toString(QKeySequence.SequenceFormat.NativeText)
    tray.set_hotkey_hint("Ctrl+Shift+R")
    assert _show_action(tray).text() == f"Show/Hide Rocky\t{native}"
    assert native in tray.toolTip()
    tray.set_hotkey_hint(None)
    assert _show_action(tray).text() == "Show/Hide Rocky"
    assert tray.toolTip() == "Rocky Desktop Pet"


def test_tray_show_action_still_toggles_after_hint(qapp):
    tray = TrayManager()
    hits = _spy(tray.toggle_requested)
    tray.set_hotkey_hint("Ctrl+Shift+R")
    _show_action(tray).trigger()
    assert hits == [True]


def test_settings_dialog_records_a_single_chord(qapp):
    dialog = SettingsDialog(current_hotkey="Ctrl+Shift+R")
    emitted = []
    dialog.hotkey_changed.connect(emitted.append)
    edit = dialog.findChild(QKeySequenceEdit)
    QTest.keyClick(edit, Qt.Key.Key_K, Qt.KeyboardModifier.ControlModifier)
    QTest.keyClick(edit, Qt.Key.Key_C, Qt.KeyboardModifier.ControlModifier)
    save = next(b for b in dialog.findChildren(QPushButton) if b.text() == "Save")
    save.click()
    assert len(emitted) == 1
    assert "," not in emitted[0]
    parse_hotkey(emitted[0])  # what the dialog saves is always registrable syntax
