# Rocky 3D Rig & Animation Reference

Reference for `tools/render_rocky_sprites.py`.

## Rig Anatomy & Limb Numbering

The official articulated figure (`Action_figure_Unsupported_STLS/`) consists of
`torso.stl` plus 5 radially arranged limbs numbered `1..5` (matching the digits
embossed on the ball-joint necks of `torso.stl`):

- **Front-facing gesturing pair:** Limbs **`1`** (viewer's right / Rocky's front-left, carries the sculpted 3-fingered open hand `1-C.stl` by default or fist `1-B.stl` with `--limb1-hand fist`) and **`5`** (Rocky's front-right).
- **Rear tripod support legs:** Limbs **`2`**, **`3`**, and **`4`**. Use `self.plant_rear(p)` when raising limbs `1` and/or `5`.
- **Hierarchy:** `root` -> `torso_ctrl` -> `torso` + 5 × (`hip_<i>` 3-DOF ball joint -> `<i>-A` -> `knee_<i>` 1-DOF elbow hinge -> `<i>-B`/`1-C`).

## Pose Dictionary Format

Every method on `Anim` returns a dict created via `self.base(yaw, height=HEIGHT)`
or `self.front_pose(height=HEIGHT)`:

```python
{
    "root": {"yaw": deg, "lift": mm_optional},   # lift > 0 raises whole rig off floor
    "height": HEIGHT,                             # hip belt height in mm (default HEIGHT)
    "torso": {
        "dz": 0.0,       # vertical bounce offset (mm)
        "pitch": 0.0,    # forward/back tilt (deg; positive leans forward)
        "roll": 0.0,     # side-to-side cocking tilt (deg)
        "yaw": 0.0,      # local torso twist (deg)
        "breath": 1.0,   # uniform carapace breathing scale (e.g. 1.0..1.03)
    },
    "limbs": {
        1: ...,  # IK or FK entry for each limb 1..5
        2: ...,
        3: ...,
        4: ...,
        5: ...,
    },
}
```

### Limb Control Modes

1. **Grounded IK (`{"ik": np.array([x, y, z])}`):**
   Solves 2-link IK so the foot tip lands exactly on the target point in root
   mm space (`z = 0.0` is exact floor contact).
   - Helper: `self.foot(i, r=STANCE_R, daz=0.0, h=0.0, fwd=0.0, side=0.0)`
   - Helper: `self.plant_rear(p, r=STANCE_R)` plants limbs `2, 3, 4` at `z = 0`.
2. **Free FK (`{"fk": (hip_yaw, elev, elbow, twist)}`):**
   All angles in degrees:
   - `hip_yaw`: horizontal swing around Z; `self.yf(i)` swings limb `i` straight
     toward Rocky's front.
   - `elev`: vertical elevation of upper limb (positive lifts up; `-60` dangles down).
   - `elbow`: 1-DOF hinge bend (positive bends inward/down; `138` curls tight for `sleep`).
   - `twist`: axial roll of upper limb (controls which plane the elbow bends in).
3. **Inward-Clapping / Tinkering Helper (`self.arm(i, k_front, elev, inward, twist_extra=0.0)`):**
   Automatically rolls upper limb `i` by ±90° so positive `inward` folds the
   forearm cleanly toward Rocky's front midline (used in `happy` clapping and
   `thinking` claw-tapping).

## Camera, Directions & Pixel-Art Pass

- **Tile size:** `TILE = 96` px (scaled 2× nearest-neighbor to `192×192` in `sprites.py`).
- **Directions (row order in 4-way sheets):** `NE`, `SE`, `SW`, `NW` — Rocky
  rotates under a fixed orthographic camera (`30°` elevation) so lighting stays
  consistent across directions.
- **Shading & Outlines:** Cycles CPU renders `4×` supersampled (`--supersample 4
  --samples 16`) multilayer EXR passes (albedo, normal, AO, object ID, depth),
  then `pixelize()` + `outline()` produce:
  - Cel-banded lighting quantized in OKLab to a ~20-tone movie mineral palette
    (warm terracotta-sandstone, oxidized copper-green verdigris patches on upper
    ridges, dark weathered granite crevices).
  - 1px outer silhouette + 1px internal object-ID & depth-crease (`crease_mm=2.5`)
    outlines.
  - Pixel ground-contact shadow (`draw_shadow`) for all states with `shadow=True`.

## Useful CLI Flags

```bash
# Verify neutral rig assembly against statue STL
python3 tools/render_rocky_sprites.py --rig-only --rig-check /tmp/rig_check.png

# Fast dry-run: verify extents & floor contact without rendering
python3 tools/render_rocky_sprites.py --plan-only

# Render only specific states (fast iteration, ~3s per state)
python3 tools/render_rocky_sprites.py --only curious,thinking

# Fast draft quality for rapid pose iteration
python3 tools/render_rocky_sprites.py --only dance --supersample 2 --samples 8
```
