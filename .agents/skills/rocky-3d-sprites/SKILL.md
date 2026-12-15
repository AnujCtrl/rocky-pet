---
name: rocky-3d-sprites
description: >-
  Author, render, preview, and wire new 96x96 2D pixel-art sprite animations
  for Rocky Desktop Pet from the official articulated 12-piece movie Rocky 3D
  STL rig in Blender (tools/render_rocky_sprites.py, "Style B", 6 degree
  eye-level camera). Use when the user asks to add a new Rocky animation/state,
  tweak an existing pose, walk, climb or zip cycle, change sprite
  colors/outlines/shadows, or re-render Rocky's sprite sheets or his ship.
---

# Rocky 3D-to-2D Sprite Workflow

Every Rocky sheet is rendered at `96×96` per tile (shown at a whole-number
scale, 2× = `192×192` at 100 % DPI) from the official Amazon MGM 12-piece
articulated *Project Hail Mary* STL figure with `tools/render_rocky_sprites.py`.
Blender only supplies geometry; the look ("Style B") is flat 2D pixel art seen
at **eye level**: an orthographic camera raised just **6°**, cel bands from one
shared palette, 1 px outlines, and all planted feet on one pixel row.

| Sheets in `assets/sprites/` | Layout |
|---|---|
| `idle.png` (8 frames), `run.png` (10) | 4 rows `NE, SE, SW, NW`; the left-hand rows are exact mirrors |
| `happy`, `excited`, `curious`, `sad`, `sleep`, `greeting` (12), `thinking` (10), `dragged` (8) | one row, facing the viewer |
| `climb.png` (8) | one row, back to the viewer, claws on ladder rails ±9 px off centre |
| `zip.png` (8) | one row, hanging from a cable that falls to the right; the app mirrors it to go left |

The ship and its trophies (`assets/ship/`) come from `tools/render_blip_a.py`,
which imports the same `style_b` pass. Change the shared palette or outline code
and both have to be rendered again.

Read [references/rig-and-poses.md](./references/rig-and-poses.md) when writing a
new pose method for the exact limb numbering, IK/FK conventions, and helpers.

## Prerequisites

1. `blender --version`: 4.2 or newer (tested on 5.3). Blender's own Python needs
   **SciPy** besides the NumPy and OpenImageIO it ships with; grip poses, blurs
   and despeckling use it. Check with:

   ```bash
   blender -b --factory-startup --python-expr "import scipy; print(scipy.__version__)"
   ```

   A distribution package of Blender uses the system Python, so the system's
   SciPy package is enough. For an official Blender build, install it into that
   build's own `python/bin/python3`.
2. The official articulated STLs (cached at
   `~/.cache/rocky-pet/rocky-statue-figure-files/Action_figure_Unsupported_STLS`,
   overridable via `ROCKY_STL_DIR` or `--stl-dir`):

   ```bash
   bash .agents/skills/rocky-3d-sprites/scripts/ensure_stls.sh
   ```

## Adding a New Animation State

### 1. Author the pose function in `tools/render_rocky_sprites.py`

1. Add a method `<name>(self, t)` (or `<name>(self, t, facing)` for a 4-row
   sheet, listed in `ROWS`) to `Anim`, where `t` runs over `[0, 1)` for a
   seamless loop (`w = tau(t)`).
   - Keep Rocky in his **low radial 5-limbed spider posture**, never upright or
     bipedal.
   - `self.tripod(p)` stands him on the three rear limbs and frees the front two;
     `self.stand(p, spread)` plants feet at given screen positions.
   - `self.reach(p, i, tip, knee)` puts a claw on an exact point (a rail, a
     cable, the other claw).
   - For airborne states set `p["root"]["lift"]` and no ground shadow.
2. Register the state in `STATES`:

   ```python
   # state, frames, ground shadow, copy under the Python asset directory (None = Rust app only)
   ("dance", 12, True, None),
   ```

### 2. Dry run (`--plan-only`, about 20 s)

```bash
python3 tools/render_rocky_sprites.py --plan-only
```

It prints each state's extent in the tile, the spread of its planted feet (keep
it near 0 px) and the worst grip miss. The camera is **not fitted** to the poses:
`MM_PER_PX` and `FLOOR_ROW` are constants, so Rocky never changes size or hops
between states, and a new state never forces the others to be rendered again. A
pose that leaves the tile has to become smaller.

### 3. Render and check

```bash
python3 tools/render_rocky_sprites.py --only dance   # one state, about 20 s
python3 tools/render_rocky_sprites.py                # all twelve, about 100 s
python3 tools/render_rocky_sprites.py --check        # only verify the files, about 1 s
```

Every render ends with the checks of `--check`: sheet size, shared palette only,
no blank frame, nothing on the tile border, grounded frames ending exactly on row
82 (the floor line is the top of row 83), no translucent pixels without a shadow,
mirrored left-hand rows, and the Python copies byte-identical. Then look at the
sheet itself (a full render also writes `assets_raw/rocky_3d_sheets_preview.png`):

- All 5 limbs stay attached at their joints and do not clip through the torso.
- The last frame runs smoothly back into frame 0.

### 4. Wire the state into the app (`crates/rocky-core`)

1. **`src/assets.rs`**: embed the sheet (`SPRITE_<NAME>`) and return it from
   `sprite_bytes`.
2. **`src/anim.rs`**: add the `AnimState` member to `ALL`, `WITH_SHEET` and
   `name()`, and give it a `default_fps()`, a `sound()` (or none) and a
   `reach_1x()`: how many rows its highest pixel is above `HEAD_TOP_PAD_1X` (39),
   which is the room speech bubbles leave.
3. **Trigger it** from `src/mind/` or `src/body/`. If he can carry something in
   that pose, add its claw to `claw_offset` in `src/mind/activities/director.rs`.
4. **`tests/gfx_audio_tests.rs`**: add the frame count and the golden sums.

These numbers belong together. Change them in the tool and in the app at once:

| In the tool | In the app |
|---|---|
| `FLOOR_ROW` (83) | `FOOT_BOTTOM_PAD_1X` (13) |
| `ZIP_GRIP_ROW` (19) | `ZIP_GRIP_ROW_1X`, and `ZIP_HANG_1X` (64 px above his feet) |
| `RAIL_PX` (9) | `RAIL_OFFSET_1X` in `gfx/props_view.rs` |
| `CLIMB_PX` (40 px per loop) | `CLIMB_FPS` (15) at 75 px/s, so the claws do not slip |
| `WALK_PX` (20 px per loop) | `RUN_FPS` (12) at 24 px/s |

The PyQt prototype in `src/rocky_pet/` still has copies of the ten older sheets
(the fourth field of `STATES`), because its tests and the HTML POC boards use
them. It needs no wiring for new states.

### 5. Verify

```bash
just test     # golden tests, physics, layout
just scene    # everything rocky-core draws over a mock desktop, as PNG
just smoke    # the Windows exe's --selftest under wine
```
