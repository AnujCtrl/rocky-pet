# Rocky Desktop Pet

Rocky from **Project Hail Mary** as a tiny native Windows desktop pet. He scuttles along
your taskbar in bold 2D pixel art drawn from the movie's own figure, lives aboard his ship
*Blip-A* with six trophies you collect together, builds Xenonite ladders and ziplines,
climbs into your taskbar to see what is in there, asks you questions, accepts gifts, keeps
you company through focus sprints, and talks in musical chords.

> "Good good good! You are best human! I know many human. Just you. But you are best!"

It is a single **~2 MB native `RockyPet.exe`** (Rust, pure Win32, no runtime or framework
to install), with a per-user **`RockyPet-Setup.exe`** installer.

## Install

| | |
|---|---|
| **Installer** | Download `RockyPet-Setup.exe` from [Releases](https://github.com/AnujCtrl/rocky-pet/releases). Per-user (no admin prompt), installs to `%LOCALAPPDATA%\Programs\RockyPet`, optional desktop icon and "start with Windows". |
| **Portable** | Download `RockyPet.exe` from the same release and double-click it. |
| **winget** | Each release attaches a filled `AnujCtrl.RockyPet.yaml`: `winget install --manifest AnujCtrl.RockyPet.yaml`. |

Every release binary ships with a `.sha256` file. Rocky keeps himself up to date from there,
see [Updates and privacy](#updates-and-privacy). Settings and progress live in
`%APPDATA%\RockyPet\` (`settings.json`, `state.json`); settings from the old Python version
(`~\.rocky-pet\settings.json`) are migrated on first start.

## What Rocky does

### *Blip-A*: Rocky's ship hub
Open **Blip-A** from the tray menu (or Rocky's right-click menu). The window *is* the ship:
bronze fin-towers, golden filament wings to the left and right, and nothing else. About half
of its rectangle is empty, and clicks there go straight through to your desktop.

- **Six hexagonal Xenonite pods**, one collectible trophy each (Astrophage Vial, Xenonite
  Prism, Tape Measure, Hail Mary Model, Friendship Badge, Eridian Star Chart). Locked ones
  are dark silhouettes; hover one to see how to earn it, click one and Rocky tells you about
  it.
- **The hub** in the middle shows your bond tier and progress, the favourite gifts found,
  and the name and quote of the trophy under the cursor. Its buttons: *Call* (he builds a
  ladder and climbs onto the bronze deck), *Focus*, *Gift*, *Set* (settings), *Min*.
- **Drag it by any bare piece of hull**; Rocky rides along on the deck, and the ship stays on
  screen. The two crystals `[–]` and `[×]`, `Esc` or Alt+F4 tuck it back into the tray, and a
  Rocky perched on the deck drops back onto the taskbar.

### Twelve things Rocky gets up to
Every few minutes, when nobody needs him, Rocky plays. Nothing pops out of thin air: he
fetches his things from the ship or from a hatch he cuts into your taskbar, sets them up,
performs, and packs everything away again. *Do Something Fun!* in the menu starts a random
one right away.

| | |
|---|---|
| **Crawlspace inspection** | climbs *into* the taskbar and pops up wherever you knock, with what he found in there |
| **Domino line** | sets up one domino every few focus minutes; the break topples the line into a bell |
| **First contact** | mimics your resting cursor, then gives it a tiny gift capsule |
| **Pressure-ball bowling** | six pins, one ball, and you may throw Rocky |
| **Private lunch** | behind a Xenonite screen. No peeking! |
| **Base-six clock** | shows your local time the way an Eridian would |
| **Taskbar jam** | a five-limb claw solo that answers your clicks in harmony |
| **Sonar ping** | maps your desktop by echolocation |
| **Ship fishing** | lowers a chain from the deck and reels up whatever bites; try your cursor |
| **Tethered hull walk** | tightens five bolts on the outside of *Blip-A* |
| **Valet parking** | marshals the ship after you moved it, and grades the landing |
| **Night watch** | blanket, lantern, and a quiet watch beside your cursor, late at night |

Knock on the taskbar three times to send him into the crawlspace yourself. His things are
drawn in a fully click-through window: they never catch a click, and the taskbar under them
keeps working.

### Gravity, ladders and ziplines
Rocky walks the taskbar with real gravity: throw him and he falls, bounces and lands; drop
him on the ship and he lands on its deck. He builds **Xenonite ladders** to climb aboard
(with Blip-A open he also visits it on his own now and then) and rides **ziplines**
across the screen (*Build a Xenonite stunt* in the menu), with proper hand-over-hand
climbing and hanging animations. The props are fully click-through, so they never get in
your way. Prefer the original diagonal bounce?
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
co-working buddy (and a growing line of dominoes), and gentle **hydration / stretch reminders** that never interrupt a
sprint. Ignoring him is always fine: he never nags or guilt-trips.

### Good desktop manners
Transparent pixels are click-through; Rocky hides on his own while a fullscreen game, video
or presentation runs; per-monitor DPI and multi-monitor aware; one instance at a time;
tray icon with tooltip and menu; a global show/hide hotkey (`Ctrl+Shift+R` by default); a
native settings window (hotkey, volume, mute, intervals, focus and hydration timers,
footsteps, pixel scale, launch on startup, automatic updates). There are no global keyboard or mouse hooks:
Rocky only looks at where the cursor is, and at the mouse button only while the cursor is on
the taskbar or on something he is playing with.

### Updates and privacy
Rocky updates himself, installed or portable, and you will hardly notice. A few minutes after
he starts, and then once a day, he asks GitHub whether there is a newer release. If there is
one, he downloads it in the background, checks its SHA-256 and that it starts, and swaps it
in the next time he is started. He never asks you to restart, and being offline is fine. If
a new version does not work on your PC, the old one comes back by itself and that release is
left alone.

- **Now, please:** *Check for updates* in the menu; he answers in his speech bubble. When a
  new version is waiting, the menu also has *Update to ... (restarts Rocky)*.
- **No, thanks:** switch off *Keep Rocky up to date* in the settings (`"auto_update": false`
  in `settings.json`). Rocky then never goes online unless you use *Check for updates*.
- **What GitHub sees:** anonymous downloads over HTTPS from `api.github.com`, `github.com`
  and GitHub's download host, with the user agent `RockyPet/<version>`. No account, no
  identifier, no telemetry, and nothing about you, your settings or your PC. Like every web
  server, GitHub sees your IP address. Rocky has no other network code.
- **Which releases:** stable versions only move to newer stable versions; previews
  (`-rc.1`) also to newer previews.
- **Where Rocky may not write** (say, a folder only an administrator can change), he does not
  try to get permission: the menu gets a link to the release page instead.

An update in progress lives in a hidden folder `RockyPet.exe.update` next to the exe and is
gone afterwards; `update.json` and `update.log` in `%APPDATA%\RockyPet\` remember what
happened. `RockyPet.exe --skip-update` starts the version that is there. Binaries are not
code-signed yet: the checksum comes from the same GitHub release as the exe, so it protects
against broken downloads, not against a hijacked GitHub account.

## How to interact

| Do this | Rocky |
|---|---|
| Click him | asks a question or offers the gift panel (or wakes up) |
| Drag him | dangles from your cursor; let go to throw him |
| Rub the mouse over him | gets petted: happy, then excited, then sparkles |
| Drag a gift or answer chip onto him | answers / accepts the gift |
| Knock (click) three times on the taskbar | climbs in to have a look; knock elsewhere and he pops up there |
| Right-click him or the tray icon | the menu: pet, ask, gift, jazz hands, stunt, **Do Something Fun!**, nap, focus, free roam, pause, mute, hide, **Open Blip-A Ship**, settings, check for updates, quit |
| `Ctrl+Shift+R` | show / hide |

## How it is built

```
crates/rocky-core   the whole pet, platform-neutral and unit-tested on Linux:
                    physics (gravity, ship deck, ladders, ziplines), mind (brain, bond,
                    trophies, Pomodoro, activities, content), rendering into premultiplied
                    BGRA canvases (sprites, bubble, panel, props, activity scenes, the
                    Blip-A ship), audio mixer
crates/rocky-pet    RockyPet.exe: the native Win32 shell (windows-sys, no GUI framework):
                    layered windows via UpdateLayeredWindow, tray, hotkey, settings
                    dialog, waveOut audio, autostart, fullscreen probe, updater, --selftest
assets/             sprite sheets, the ship and its trophies, baked voice clips,
                    content.json, font, icon (all embedded)
installer/          Inno Setup script, build.ps1 (build + selftest + package), winget
tools/              the offline asset pipeline (Blender sprites and ship, voice, content)
```

The shell and the core talk through one small protocol (`rocky_core::io`): the shell sends
`Input`s (ticks, monitors, mouse gestures, the cursor, menu picks, ship events) and applies
the `Output`s it gets back (move and draw Rocky, show the bubble / panel / prop / activity /
ship, play a sound, save state). Everything Rocky shows is drawn by the core; the shell only puts
pixels on screen and turns Win32 messages into inputs. The exe imports only Windows system
DLLs.

`RockyPet.exe --selftest` boots every OS surface the app uses (layered windows and their
click-through styles, the Blip-A window end to end, all twelve activities, tray, hotkey,
audio, persistence, a whole update and a rollback on throwaway copies, the core checks) and exits non-zero on any failure; CI runs it on `windows-latest`.

## Building

Needs Rust (stable) and [`just`](https://just.systems). On Linux the Windows build
cross-compiles without sudo; `smoke` and `wine` need wine and Xvfb.

```bash
just test     # unit + golden tests for the whole workspace (Linux)
just clippy   # rustfmt check + clippy (warnings are errors), Linux and Windows MSVC
just win      # cross-build target/x86_64-pc-windows-gnu/release/RockyPet.exe
just smoke    # just win, then RockyPet.exe --selftest under wine in a 1080p Xvfb
just wine     # just win, then run Rocky under wine on your desktop
just update-e2e   # Rocky updates himself under wine from a local stand-in for GitHub
just scene    # render everything rocky-core draws over a mock desktop to PNG
```

The exe has to know which release it is, because `v0.1.0-rc.1` and `v0.1.0` are built from
the same crate version. `just win v0.1.0-rc.2` (or `installer/build.ps1 -Tag v0.1.0-rc.2`)
builds that release; without a tag you get a `0.1.0+dev` build, which never looks for updates
and never replaces itself.

On Windows, `pwsh installer/build.ps1` builds the MSVC release (static CRT), runs the
selftest, compiles `RockyPet-Setup.exe` with Inno Setup 6, round-trips a silent install
and uninstall, and writes the SHA256 files.

## Asset pipeline (offline)

The app embeds finished assets; these tools regenerate them. Run them from the repo root,
then `just test` (golden tests) and `just smoke`.

```bash
# Sprites: the twelve 96x96 sheets in 2D pixel art, seen at eye level (a 6 degree camera),
# from the official articulated Rocky STL rig. Needs Blender 4.2+ (tested on 5.3) whose
# Python has SciPy; STLs in ~/.cache/rocky-pet/rocky-statue-figure-files/... or --stl-dir
python3 tools/render_rocky_sprites.py --check         # only verify the sheets on disk (~1 s)
python3 tools/render_rocky_sprites.py --plan-only     # framing + floor contact (~20 s)
python3 tools/render_rocky_sprites.py --only climb    # one state (~20 s)
python3 tools/render_rocky_sprites.py                 # every sheet (~100 s)

# Ship: the Blip-A hull, its layout JSON and the six trophies, in the same style
python3 tools/render_blip_a.py                        # --check only verifies the files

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

MIT. See [LICENSE](LICENSE).
