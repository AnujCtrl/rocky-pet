---
name: rocky-3d-sprites
description: >-
  Author, render, preview, and wire new 96x96 pixel-art sprite animations for
  Rocky Desktop Pet using the official articulated 12-piece movie Rocky 3D STL
  rig in Blender (tools/render_rocky_sprites.py). Use when the user asks to add
  a new Rocky animation/state, tweak an existing pose or walk cycle, change
  sprite colors/outlines/shadows, or re-render Rocky's sprite sheets.
---

# Rocky 3D-to-Pixel Sprite Workflow

All Rocky sprites (`idle.png`, `run.png`, and `emotions/*.png`) are rendered at
`96×96` (displayed 2× crisp at `192×192`) directly from the official Amazon MGM
12-piece articulated *Project Hail Mary* STL figure via Blender (`tools/render_rocky_sprites.py`).

Read [references/rig-and-poses.md](./references/rig-and-poses.md) when writing a
new pose method for the exact limb numbering, IK/FK coordinate conventions, and
helper APIs.

## Prerequisites

1. Verify `blender` is installed (`blender --version`, tested on Blender 5.3).
2. Ensure the official articulated STLs exist locally (cached at
   `~/.cache/rocky-pet/rocky-statue-figure-files/Action_figure_Unsupported_STLS`,
   overridable via `ROCKY_STL_DIR` or `--stl-dir`):

   ```bash
   bash .agents/skills/rocky-3d-sprites/scripts/ensure_stls.sh
   ```

## Adding a New Animation State

### 1. Author the pose function in `tools/render_rocky_sprites.py`

1. Add a method `<name>(self, t)` (or `<name>(self, t, dirdeg)` for 4-way
   directional states) to `Anim` in `tools/render_rocky_sprites.py`, where
   `t` runs over `[0, 1)` for a seamless loop (`w = tau(t)`).
   - Keep Rocky in his **low radial 5-limbed spider posture** — never upright
     or bipedal.
   - Use `self.plant_rear(p)` + `self.arm(i, ...)` / `{"fk": ...}` for
     gesturing states, or `{"ik": self.foot(i, ...)}` for grounded legs.
   - For airborne states (no ground contact), set `p["root"]["lift"]` and set
     `shadow=False` in `STATES`.
2. Register the state in `STATES`:
   ```python
   # (name, relative_path, frame_count, directional, shadow)
   ("dance", "emotions/dance.png", 12, False, True),
   ```
   - Front-facing emotion/action sheets render as `N×1` horizontal strips
     (`N*96 × 96`). Use 8–12 frames.
   - Directional sheets render as 4 rows (`NE, SE, SW, NW`) × `N` cols.

### 2. Dry-run framing & floor contact (`--plan-only`)

Run this before rendering to confirm no feet sink below `z = 0` and check how
the new pose affects global camera framing (`ortho_scale`):

```bash
python3 tools/render_rocky_sprites.py --plan-only
```

- Fix any `WARNING: <name> sinks ... mm below the floor` before rendering.
- **Important:** `cam.fit(...)` computes one shared `ortho_scale` across *all*
  entries in `STATES` so Rocky's pixel size never pops between animations.
  - If `ortho_scale` did **not** change, render just your new state (~3s):
    ```bash
    python3 tools/render_rocky_sprites.py --only <name>
    ```
  - If `ortho_scale` **did** change (e.g. limbs reach further out than before),
    re-render all sheets (~30s) so every state stays at the exact same scale
    and regenerates `assets_raw/rocky_3d_sheets_preview.png`:
    ```bash
    python3 tools/render_rocky_sprites.py
    ```

### 3. Visually inspect the rendered sprite sheet

Open the output PNG (`src/rocky_pet/assets/emotions/<name>.png` and/or
`assets_raw/rocky_3d_sheets_preview.png`) and verify:
- Zero `touches the tile border` warnings (at least 7px transparent padding).
- All 5 limbs stay firmly attached at their ball/elbow joints with no clipping
  through the torso.
- Ground shadow is present on grounded states and absent on airborne states.
- Loop continuity: last frame transitions smoothly back into frame 0.
- Optional limb-1 hand swap: pass `--limb1-hand fist` if a pose needs the
  closed fist (`1-B.stl`) instead of the default open 3-fingered hand (`1-C.stl`).

### 4. Wire the new state into the app

1. **`src/rocky_pet/sprites.py`:** Add the new enum member to `AnimState` and
   register its filename in `_EMOTION_SHEETS` (auto-detects `N×1` strip width
   and scales 96px → 192px with `FastTransformation`).
2. **`src/rocky_pet/engine.py`:** If the animation needs its own state-machine
   lifecycle, add a `State` member and ensure `tick()` pauses roaming during it.
3. **`src/rocky_pet/app.py`:** Add the state to `EMOTION_ANIM` and
   `EMOTION_FPS`, and trigger it via `self._play_emotion_anim("<name>")`.
4. **`src/rocky_pet/audio.py` (optional):** If the animation needs a matching
   movie-style sound, load the `rocky-voice-synth` skill.
5. **`rocky.spec`:** Already bundles the whole `src/rocky_pet/assets` directory
   recursively — no spec change needed for new files in `assets/emotions/`.

### 5. Verify with tests

Add coverage in `tests/test_sprites.py` (and `tests/test_engine.py` if adding a
`State`), then run the full offscreen suite:

```bash
QT_QPA_PLATFORM=offscreen PYTHONPATH=src pytest -v
```
