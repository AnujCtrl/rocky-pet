# Rocky 3D Rig & Animation Reference

Reference for `tools/render_rocky_sprites.py`.

## Rig Anatomy & Limb Numbering

The official articulated figure (`Action_figure_Unsupported_STLS/`) consists of
`torso.stl` plus 5 radially arranged limbs numbered `1..5` (matching the digits
embossed on the ball-joint necks of `torso.stl`):

- **Front-facing gesturing pair:** Limbs **`1`** (viewer's right / Rocky's front-left, carries the sculpted 3-fingered open hand `1-C.stl` by default or fist `1-B.stl` with `--limb1-hand fist`) and **`5`** (Rocky's front-right).
- **Rear tripod support legs:** Limbs **`2`**, **`3`**, and **`4`**. Use `self.tripod(p)` when raising limbs `1` and/or `5`.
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

1. **Grounded IK (`{"ik": np.array([x, y, z]), "h": h}`):**
   Solves 2-link IK so the foot's lowest point lands exactly on the floor *row*
   (plus `h` mm). At eye level a foot further back has to stand a little higher to
   end on the same pixel row, so never write `z = 0` by hand: `floor_z(y)` knows.
   - Helper: `self.plant(yaw, i, x, h=0.0)` for one foot at screen x (mm).
   - Helper: `self.stand(p, spread)` plants limbs left to right at the screen
     positions in `spread`.
   - Helper: `self.tripod(p)` does that for the rear limbs `2, 3, 4`.
2. **Free FK (`{"fk": (hip_yaw, elev, elbow, twist)}`):**
   All angles in degrees:
   - `hip_yaw`: horizontal swing around Z; `self.yf(i)` swings limb `i` straight
     toward Rocky's front.
   - `elev`: vertical elevation of upper limb (positive lifts up; `-60` dangles down).
   - `elbow`: 1-DOF hinge bend (positive bends inward/down; `138` curls tight for `sleep`).
   - `twist`: axial roll of upper limb (controls which plane the elbow bends in).
3. **Reaching (`self.reach(p, i, tip, knee, knee_w=0.12)`):**
   Returns an FK entry whose claw tip lands on the world point `tip` with the elbow
   near `knee` (a SciPy least-squares solve within the elbow's limits). Used for
   claws that touch each other (`happy`, `thinking`), the ladder rails (`climb`) and
   the cable (`zip`). Set `p["torso"]` first: the solve starts from it.
   `--plan-only` prints the worst miss.

`self.fronts(yaw)` gives the two front limbs as (screen left, screen right), and
`self.settle(p)` the lift that rests a folded FK pose on the floor (`sleep`).

## Camera, Directions & Pixel-Art Pass

- **Tile size:** `TILE = 96` px, `MM_PER_PX = 1.417`. Both are fixed for every
  state, and so is the floor line (`FLOOR_ROW = 83`).
- **Camera:** orthographic, `CAM_ELEV = 6°` above eye level: a 2D side view with
  just enough tilt to see the top of the carapace.
- **Directions (row order in 4-way sheets):** `NE`, `SE`, `SW`, `NW`. Only `NE`
  and `SE` are rendered. The left-hand rows are mirrored *before* shading, so the
  silhouette is an exact mirror while the key light still comes from the upper
  left.
- **Shading & Outlines:** Cycles renders 8× supersampled geometry passes
  (`--supersample 8 --samples 12`: albedo, normal, AO, object ID, depth) without
  any light. `style_b` then does the drawing:
  - `pixelize()`: cel bands quantized in OKLab to one shared palette (terracotta
    and ochre sandstone, verdigris patches, dark granite, plus the accents the
    ship and the trophies use).
  - `outline()`: 1 px `#201614` silhouette and 1 px inner lines where parts
    overlap or the depth jumps.
  - `contact_shadow()`: a pixel shadow under the feet of states that have one.

## Useful CLI Flags

```bash
# Verify neutral rig assembly against statue STL
python3 tools/render_rocky_sprites.py --rig-only --rig-check /tmp/rig_check.png

# Dry run: extents, floor contact and grip accuracy without rendering (about 20 s)
python3 tools/render_rocky_sprites.py --plan-only

# Render only specific states (about 20 s for one strip), outside the repo
python3 tools/render_rocky_sprites.py --only climb,zip --out-dir /tmp/sheets --mirror-dir '' --preview ''

# Draft quality for rapid pose iteration
python3 tools/render_rocky_sprites.py --only climb --supersample 4 --samples 4 \
    --out-dir /tmp/sheets --mirror-dir '' --preview ''
```
