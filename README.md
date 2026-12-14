# Rocky Desktop Pet

A desktop pet featuring Rocky from **Project Hail Mary** — a pixel-art alien companion rendered from the official articulated 3D movie model that roams your screen, asks questions, accepts gifts, naps, waves jazz hands, and speaks in movie-inspired musical chords.

> "Good good good! You are best human! I know many human. Just you. But you are best!"

## Features

- **Movie-accurate 96×96 pixel art** — Rendered from the official 12-piece articulated movie Rocky STL rig in Blender with cel-banded terracotta/verdigris mineral shading, internal depth creases, and crisp 2× scaling
- **Desktop roaming & 4-way iso scuttle** — Rocky scuttles diagonally across your screen on all 5 radial limbs (`NE`/`SE`/`SW`/`NW`), bouncing off screen edges
- **Rich animation states** — 8-frame 4-way idle, 10-frame 4-way scuttle, plus dedicated `happy`, `excited` ("Amaze!"), `curious`, `sad`, `greeting` ("Jazz hands!"), `thinking` (tinkering), `sleep` ("Watch me sleep!"), and `dragged` animations
- **Grab & carry** — Pick Rocky up with the mouse and carry him around your desktop while his 5 limbs dangle and flail
- **Auto-sleep & wake** — Rocky curls up and naps after a period of inactivity; click or drag him to wake him up
- **Questions & gifts** — Movie trivia, personal check-ins, and 10 gift items (Astrophage, Xenonite, Friendship Badge, etc.) in a responsive drag-and-drop panel
- **Movie-style voice synth** — Pure-NumPy chord synthesizer modeled on the film's sound design: whale-like pitch glides, hollow ocarina/jug/clarinet chords, modal granite stone resonance, and mineral claw taps
- **System tray & global hotkey** — Show/Hide via tray menu or customizable global hotkey (`Ctrl+Shift+R` default on Windows / X11 with `pynput`), volume slider, and quit

## Quick Start

### From source

```bash
git clone https://github.com/AnujCtrl/rocky-pet.git
cd rocky-pet
python3 -m venv .venv
source .venv/bin/activate  # or .venv\Scripts\activate on Windows
pip install -e .
python -m rocky_pet.main
```

### Windows executable

Download `RockyPet.exe` from [Releases](https://github.com/AnujCtrl/rocky-pet/releases) and double-click to run.

## How It Works

Rocky appears on your screen as a transparent pixel-art overlay — click through transparent areas to interact with your desktop normally.

- **Click Rocky** to trigger a question or gift panel (or wake him if he's sleeping)
- **Drag Rocky** by clicking and moving him around the screen
- **Drag items** from the panel onto Rocky to answer or give gifts
- **Wait** and Rocky will occasionally ask questions, tinker, share quotes, or curl up for a nap
- **Press your toggle hotkey** (default `Ctrl+Shift+R`) or **right-click the tray icon** to show/hide, open settings, or quit

## Tech Stack

- Python 3.12+ + PyQt6 (transparent frameless overlay, drag-and-drop, native Win32 hotkey filter)
- NumPy (movie-style chord & modal granite resonance synthesizer)
- Blender 5+ (`tools/render_rocky_sprites.py` for re-rendering 96×96 pixel-art sheets from the official articulated STL rig)
- PyInstaller (single-file `RockyPet.exe` packaging)

## Re-rendering or Adding Sprite Animations

With Blender installed and the official articulated Rocky STLs cached at `~/.cache/rocky-pet/rocky-statue-figure-files/Action_figure_Unsupported_STLS` (or passed via `--stl-dir` / `ROCKY_STL_DIR`):

```bash
# Dry-run framing & floor-contact check
python3 tools/render_rocky_sprites.py --plan-only

# Re-render a single state (~3s) or all 10 sheets (~30s)
python3 tools/render_rocky_sprites.py --only excited
python3 tools/render_rocky_sprites.py
```

## Building the Windows .exe

```bash
pip install -e ".[dev]"
pyinstaller rocky.spec --clean
# Output: dist/RockyPet.exe
```

## Running Tests

```bash
QT_QPA_PLATFORM=offscreen PYTHONPATH=src pytest -v
```

## License

MIT
