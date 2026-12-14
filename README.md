# Rocky Desktop Pet

Rocky from **Project Hail Mary** as a tiny native Windows desktop pet. He scuttles along
your taskbar in movie-accurate pixel art, lives aboard his ship *Blip-A* with a trophy
shelf you fill together, builds Xenonite ladders and ziplines, asks you questions, accepts
gifts, keeps you company through focus sprints, and talks in musical chords.

> "Good good good! You are best human! I know many human. Just you. But you are best!"

It is a single **~2 MB native `RockyPet.exe`** (Rust, pure Win32, no runtime or framework
to install), with a per-user **`RockyPet-Setup.exe`** installer.

## Install

| | |
|---|---|
| **Installer** | Download `RockyPet-Setup.exe` from [Releases](https://github.com/AnujCtrl/rocky-pet/releases). Per-user (no admin prompt), installs to `%LOCALAPPDATA%\Programs\RockyPet`, optional desktop icon and "start with Windows". |
| **Portable** | Download `RockyPet.exe` from the same release and double-click it. |
| **winget** | Each release attaches a filled `AnujCtrl.RockyPet.yaml`: `winget install --manifest AnujCtrl.RockyPet.yaml`. |

Every release binary ships with a `.sha256` file. Settings and progress live in
`%APPDATA%\RockyPet\` (`settings.json`, `state.json`); settings from the old Python version
(`~\.rocky-pet\settings.json`) are migrated on first start.

## What Rocky does

### *Blip-A*: Rocky's ship hub and trophy shelf
Open **Blip-A** from the tray menu (or Rocky's right-click menu): a pixel-art obsidian hull
with Xenonite-teal and amber trim that floats just above your taskbar.

- **Status strip**: your bond tier and progress bar, favourite gifts found, best trivia
  streak, and the running focus sprint.
- **Trophy shelf**: six collectible trophies (Astrophage Vial, Xenonite Prism, Tape
  Measure, Hail Mary Model, Friendship Badge, Eridian Star Chart). Locked ones are "???"
  silhouettes; hover one to see how to earn it, click one and Rocky tells you about it.
- **Action bar**: *Call Rocky* (he builds a ladder and climbs onto the hull roof), *Focus*,
  *Gift*, *Settings*, *Minimize*.
- **It is a real window**: drag it by the title bar (Rocky rides along on the roof), and it
  stays on screen. `[–]`, `[×]`, `Esc` or Alt+F4 tuck it back into the tray, and a Rocky
  perched on the roof drops back onto the taskbar.

### Gravity, ladders and ziplines
Rocky walks the taskbar with real gravity: throw him and he falls, bounces and lands; drop
him on the ship and he lands on its roof. He builds **Xenonite ladders** to climb aboard
(with Blip-A open he also visits it on his own now and then) and rides **ziplines**
across the screen (*Build a Xenonite stunt* in the menu). The props are fully
click-through, so they never get in your way. Prefer the original diagonal bounce?
Switch on **Free roam**.

### Tactile petting
Rub the mouse back and forth over Rocky to pet him. He warms up from happy to excited
with a swelling chord, and gold and verdigris sparkles twinkle around him.

### Questions, gifts and check-ins
- **41 questions**: movie trivia, fun ones, and empathetic personal check-ins ("You drink
  water? Water important!") where every answer gets its own reaction.
- **15 gifts** (Astrophage, Xenonite, a tape measure, a rubber duck, a lone sock...) to drag
  onto Rocky; four of them are secret favourites.
- **39 quotes**, tinkering, naps when you are away, and a welcome back when you return.
- A **friendship bond** with five tiers, from *Strange Alien* to *Fist My Bump!*

### Focus and wellbeing
**Pomodoro focus sprints** (25/5 minutes by default, all adjustable) with Rocky as your
co-working buddy, and gentle **hydration / stretch reminders** that never interrupt a
sprint. Ignoring him is always fine: he never nags or guilt-trips.

### Good desktop manners
Transparent pixels are click-through; Rocky hides on his own while a fullscreen game, video
or presentation runs; per-monitor DPI and multi-monitor aware; one instance at a time;
tray icon with tooltip and menu; a global show/hide hotkey (`Ctrl+Shift+R` by default); a
native settings window (hotkey, volume, mute, intervals, focus and hydration timers,
footsteps, pixel scale, launch on startup).

## How to interact

| Do this | Rocky |
|---|---|
| Click him | asks a question or offers the gift panel (or wakes up) |
| Drag him | dangles from your cursor; let go to throw him |
| Rub the mouse over him | gets petted: happy, then excited, then sparkles |
| Drag a gift or answer chip onto him | answers / accepts the gift |
| Right-click him or the tray icon | the menu: pet, ask, gift, jazz hands, stunt, nap, focus, free roam, pause, mute, hide, **Open Blip-A Ship**, settings, quit |
| `Ctrl+Shift+R` | show / hide |

## How it is built

```
crates/rocky-core   the whole pet, platform-neutral and unit-tested on Linux:
                    physics (gravity, ship roof, ladders, ziplines), mind (brain, bond,
                    trophies, Pomodoro, content), rendering into premultiplied BGRA
                    canvases (sprites, bubble, panel, props, the Blip-A ship), audio mixer
crates/rocky-pet    RockyPet.exe: the native Win32 shell (windows-sys, no GUI framework):
                    layered windows via UpdateLayeredWindow, tray, hotkey, settings
                    dialog, waveOut audio, autostart, fullscreen probe, --selftest
assets/             sprite sheets, baked voice clips, content.json, font, icon (embedded)
installer/          Inno Setup script, build.ps1 (build + selftest + package), winget
tools/              the offline asset pipeline (Blender sprites, voice baking, content)
```

The shell and the core talk through one small protocol (`rocky_core::io`): the shell sends
`Input`s (ticks, monitors, mouse gestures, menu picks, ship events) and applies the
`Output`s it gets back (move and draw Rocky, show the bubble / panel / prop / ship, play a
sound, save state). Everything Rocky shows is drawn by the core; the shell only puts
pixels on screen and turns Win32 messages into inputs. The exe imports only Windows system
DLLs.

`RockyPet.exe --selftest` boots every OS surface the app uses (layered windows and their
click-through styles, the Blip-A window end to end, tray, hotkey, audio, persistence, the
core checks) and exits non-zero on any failure; CI runs it on `windows-latest`.

## Building

Needs Rust (stable) and [`just`](https://just.systems). On Linux the Windows build
cross-compiles without sudo; `smoke` and `wine` need wine and Xvfb.

```bash
just test     # unit + golden tests for the whole workspace (Linux)
just clippy   # rustfmt check + clippy (warnings are errors), Linux and Windows MSVC
just win      # cross-build target/x86_64-pc-windows-gnu/release/RockyPet.exe
just smoke    # just win, then RockyPet.exe --selftest under wine in a 1080p Xvfb
just wine     # just win, then run Rocky under wine on your desktop
just scene    # render everything rocky-core draws over a mock desktop to PNG
```

On Windows, `pwsh installer/build.ps1` builds the MSVC release (static CRT), runs the
selftest, compiles `RockyPet-Setup.exe` with Inno Setup 6, round-trips a silent install
and uninstall, and writes the SHA256 files.

## Asset pipeline (offline)

The app embeds finished assets; these tools regenerate them. Run them from the repo root,
then `just test` (golden tests) and `just smoke`.

```bash
# Sprites: render the 96x96 pixel-art sheets from the official articulated Rocky STL rig
# (Blender 5+; STLs in ~/.cache/rocky-pet/rocky-statue-figure-files/... or --stl-dir)
python3 tools/render_rocky_sprites.py --plan-only     # framing + floor-contact check
python3 tools/render_rocky_sprites.py --only excited  # one state (~3 s)
python3 tools/render_rocky_sprites.py                 # every sheet (~30 s)

# Voice: bake the nine chord clips into assets/sounds/*.wav (deterministic)
PYTHONPATH=src .venv/bin/python3 tools/bake_sounds.py

# Content: questions, quotes and gifts -> assets/content.json
PYTHONPATH=src python3 tools/export_content.py

# Icon: assets/rocky.ico + rocky_icon.png from the idle sheet (needs Pillow)
python3 tools/make_icon.py
```

`src/rocky_pet/` is the original PyQt6 prototype. The Rust app no longer runs it, but its
NumPy chord synthesizer and content are the sources the tools above bake from; its tests
run with `just pytest`.

## License

MIT
