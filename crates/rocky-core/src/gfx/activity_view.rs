//! Everything on stage during Rocky's activities (`mind::activities`), in the same Style B
//! pixel art as Rocky and *Blip-A*.
//!
//! [`render_activity`] turns an [`ActivityScene`] into one tight, click-through canvas for a
//! window directly above Rocky's (below his speech bubble): the privacy screen hides him,
//! the pressure ball encloses him, and the rim of a floor hatch covers his feet. While he
//! climbs through a hatch the shell also cuts his own sprite off at the floor with
//! [`clip_below`].
//!
//! Every piece is drawn at 1x on a layer of its own and placed at its exact physical pixel,
//! so a carried item never jitters against Rocky's claw. A brisk stow
//! (`ActivityScene::stow`) shrinks the layers of the interrupted activity into its hatch.

use std::f32::consts::{FRAC_PI_2, TAU};

use crate::geom::{IRect, IVec2, Vec2};
use crate::gfx::props_view::{
    AMBER, AMBER_HOT, MAX_AREA_PX, MAX_SIDE_PX, XENONITE, XENONITE_LIGHT, XENONITE_SHADE,
};
use crate::gfx::raster::{Canvas, Mask, Rgba, premul};
use crate::mind::activities::{
    ActivityKind, ActivityProp, ActivityScene, BALL_R_1X, Bell, CLOCK_H_1X, CLOCK_W_1X,
    CarriedItem, Catch, Domino, HatchSite, HatchState, Note, Pin, SCREEN_H_1X, SCREEN_W_1X,
    SonarLabel, SonarRing, Spark, TOOL_HATCH_HALF_1X, ValetSignal, Wand,
};

// Style B (tools/render_rocky_sprites.py).
/// Crisp dark outline of everything.
pub const INK: Rgba = [0x20, 0x16, 0x14, 0xFF];
const SOOT: Rgba = [0x2C, 0x20, 0x1D, 0xFF];
const GRANITE: Rgba = [0x57, 0x40, 0x39, 0xFF];
const STONE: Rgba = [0xA8, 0x96, 0x86, 0xFF];
const STONE_LIGHT: Rgba = [0xD2, 0xC4, 0xB2, 0xFF];
const RUST: Rgba = [0x5E, 0x34, 0x25, 0xFF];
const CLAY: Rgba = [0x7D, 0x45, 0x30, 0xFF];
const TERRA: Rgba = [0x9C, 0x5A, 0x3B, 0xFF];
const SANDSTONE: Rgba = [0xD0, 0x8D, 0x62, 0xFF];
const SAND_LIGHT: Rgba = [0xE6, 0xAD, 0x84, 0xFF];
const BRONZE_DARK: Rgba = [0x6F, 0x4F, 0x2E, 0xFF];
const BRONZE: Rgba = [0xAE, 0x86, 0x4D, 0xFF];
const BRASS: Rgba = [0xC9, 0xA4, 0x66, 0xFF];
const BRASS_LIGHT: Rgba = [0xF0, 0xDC, 0xAE, 0xFF];
const VERDIGRIS_DEEP: Rgba = [0x1E, 0x3D, 0x3A, 0xFF];
const VERDIGRIS_DARK: Rgba = [0x2B, 0x5A, 0x52, 0xFF];
const VERDIGRIS: Rgba = [0x51, 0x9E, 0x88, 0xFF];
const VERDIGRIS_LIGHT: Rgba = [0xA2, 0xDF, 0xC4, 0xFF];
const PAPER: Rgba = [0xF7, 0xEE, 0xDC, 0xFF];
const TAPE: Rgba = [0xF2, 0xC9, 0x4C, 0xFF];

/// No coordinate further out than this is taken seriously (px).
const FAR: i32 = 1 << 20;
/// How deep a hatch looks from the front (1x px).
const MOUTH_1X: i32 = 9;
/// The front rim of a hatch covers this much above its near edge: things inside a hatch are
/// cut off here, below the floor line (1x px).
const RIM_1X: i32 = 3;

// --------------------------------------------------------------------------------------
// Public API
// --------------------------------------------------------------------------------------

/// Draw `scene` at Rocky's integer `scale`: the canvas and the screen rectangle to show it
/// at (same size). A scene without anything to see yet (Rocky is still on his way) gives a
/// single transparent pixel, so the shell needs no special case.
pub fn render_activity(scene: &ActivityScene, scale: u32) -> (Canvas, IRect) {
    let mut stage = Stage::new(scale);
    if let Some(h) = &scene.hatch {
        stage.hatch(h);
    }
    for prop in &scene.props {
        let first = stage.layers.len();
        stage.prop(prop);
        if belongs_to(prop, scene.kind)
            && let Some(h) = &scene.hatch
        {
            stage.stow(first, h, scene.stow);
        }
    }
    if let Some(item) = scene.carried_item {
        let first = stage.layers.len();
        stage.centred(item_art(item), scene.carried_at);
        // It comes out of (and goes into) the hatch he is at, or the one he pops out of.
        if let Some(h) = scene.hatch.or_else(|| scene.peek_hatch()) {
            let rim = h.pos.y.saturating_add(RIM_1X * stage.s);
            let x = (sane(scene.carried_at).x - sane(h.pos).x).abs();
            if x <= h.half_w * stage.s {
                stage.clip_from(first, rim);
            }
        }
    }
    stage.compose(scene.carried_at)
}

/// Draw `item` the way Rocky holds it, at `scale`, into `dst` (resized to fit tightly).
/// Show it centred on `ActivityScene::carried_at`.
pub fn render_carried_item(item: CarriedItem, scale: u32, dst: &mut Canvas) {
    *dst = item_art(item).scaled(scale);
}

/// Make everything of `canvas`, shown at `rect`, transparent from screen row `y` down
/// (`ActivityScene::rocky_clip_y`): Rocky disappears into the hatch instead of standing in
/// front of the taskbar.
pub fn clip_below(canvas: &mut Canvas, rect: IRect, y: Option<i32>) {
    let Some(y) = y else {
        return;
    };
    let from = y.saturating_sub(rect.top).clamp(0, canvas.h as i32);
    let rows = IRect::new(0, from, canvas.w as i32, canvas.h as i32);
    if !rows.is_empty() {
        canvas.set_rect(rows, [0; 4]);
    }
}

/// `prop` is part of `kind`'s show (dominoes may stand around during any other).
fn belongs_to(prop: &ActivityProp, kind: ActivityKind) -> bool {
    !matches!(prop, ActivityProp::Dominoes { .. }) || kind == ActivityKind::DominoLine
}

// --------------------------------------------------------------------------------------
// Layers
// --------------------------------------------------------------------------------------

/// One piece of art at 1x, its top-left corner in screen px.
struct Layer {
    art: Canvas,
    at: IVec2,
    /// Nothing is visible from this screen row down.
    clip_y: Option<i32>,
}

impl Layer {
    fn rect(&self, s: i32) -> IRect {
        let r = IRect::from_xywh(
            self.at.x,
            self.at.y,
            self.art.w as i32 * s,
            self.art.h as i32 * s,
        );
        match self.clip_y {
            Some(y) => IRect::new(r.left, r.top, r.right, r.bottom.min(y).max(r.top)),
            None => r,
        }
    }
}

struct Stage {
    s: i32,
    layers: Vec<Layer>,
}

fn sane(p: IVec2) -> IVec2 {
    IVec2::new(p.x.clamp(-FAR, FAR), p.y.clamp(-FAR, FAR))
}

/// `v` clamped to `0..=1` (NaN = 0).
fn unit(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// `rgba` at `k` (0.0..=1.0) of its opacity.
fn faded(rgba: Rgba, k: f32) -> Rgba {
    [
        rgba[0],
        rgba[1],
        rgba[2],
        (f32::from(rgba[3]) * unit(k)).round() as u8,
    ]
}

impl Stage {
    fn new(scale: u32) -> Self {
        Self {
            s: scale.clamp(1, 16) as i32,
            layers: Vec::new(),
        }
    }

    /// Longest span of one layer, 1x px.
    fn max_1x(&self) -> i32 {
        (MAX_SIDE_PX / 2) as i32 / self.s
    }

    /// Put `art` on stage with its cell `pivot` at screen position `at`.
    fn put(&mut self, art: Canvas, pivot: IVec2, at: IVec2) {
        let Some(ink) = art.ink_bounds() else {
            return;
        };
        let at = sane(at) + (ink.top_left() - pivot) * self.s;
        let art = if ink == art.rect() {
            art
        } else {
            crop(&art, ink)
        };
        self.layers.push(Layer {
            art,
            at,
            clip_y: None,
        });
    }

    /// Centre of `art` at `at`.
    fn centred(&mut self, art: Canvas, at: IVec2) {
        let half = IVec2::new(art.w as i32 * self.s / 2, art.h as i32 * self.s / 2);
        self.put(art, IVec2::ZERO, sane(at) - half);
    }

    /// Bottom centre of `art` at `at`.
    fn standing(&mut self, art: Canvas, at: IVec2) {
        let size = IVec2::new(art.w as i32 * self.s / 2, art.h as i32 * self.s);
        self.put(art, IVec2::ZERO, sane(at) - size);
    }

    /// Hide what the layers from `first` on show from screen row `y` down.
    fn clip_from(&mut self, first: usize, y: i32) {
        for layer in &mut self.layers[first..] {
            layer.clip_y = Some(layer.clip_y.map_or(y, |c| c.min(y)));
        }
    }

    /// Squeeze the layers from `first` on into the hatch: `k` of the way.
    fn stow(&mut self, first: usize, hatch: &HatchState, k: f32) {
        let k = unit(k);
        if k <= 0.0 {
            return;
        }
        let keep = 1.0 - k;
        let mouth = sane(hatch.pos) + IVec2::new(0, 8 * self.s);
        for layer in &mut self.layers[first..] {
            let (w, h) = (layer.art.w as f32, layer.art.h as f32);
            let (nw, nh) = ((w * keep).round() as u32, (h * keep).round() as u32);
            let mut small = Canvas::new(nw, nh);
            for y in 0..nh as i32 {
                for x in 0..nw as i32 {
                    let sx = ((x as f32 + 0.5) * w / nw as f32) as i32;
                    let sy = ((y as f32 + 0.5) * h / nh as f32) as i32;
                    small.put(x, y, layer.art.pixel(sx, sy));
                }
            }
            layer.art = small;
            let by = (layer.at - mouth).as_vec2() * keep;
            layer.at = mouth + by.round();
        }
        self.clip_from(first, hatch.pos.y.saturating_add(RIM_1X * self.s));
    }

    fn compose(self, fallback: IVec2) -> (Canvas, IRect) {
        let s = self.s;
        let mut bounds: Option<IRect> = None;
        for layer in &self.layers {
            let r = layer.rect(s);
            if r.is_empty() {
                continue;
            }
            let grown = bounds.map_or(r, |b| b.union(&r));
            let (w, h) = (i64::from(grown.width()), i64::from(grown.height()));
            // Garbage coordinates must not allocate gigabytes: what is too far away from the
            // rest is left out.
            if w <= MAX_SIDE_PX && h <= MAX_SIDE_PX && w * h <= MAX_AREA_PX {
                bounds = Some(grown);
            }
        }
        let Some(b) = bounds else {
            let at = sane(fallback);
            return (Canvas::new(1, 1), IRect::from_xywh(at.x, at.y, 1, 1));
        };
        let mut canvas = Canvas::new(b.width() as u32, b.height() as u32);
        for layer in &self.layers {
            let Some(r) = layer.rect(s).intersection(&b) else {
                continue;
            };
            for y in r.top..r.bottom {
                let sy = (y - layer.at.y).div_euclid(s);
                for x in r.left..r.right {
                    let p = layer.art.pixel((x - layer.at.x).div_euclid(s), sy);
                    if p[3] != 0 {
                        canvas.blend(x - b.left, y - b.top, p);
                    }
                }
            }
        }
        (canvas, b)
    }

    /// Screen vector in whole 1x cells.
    fn cells(&self, d: IVec2) -> IVec2 {
        let max = self.max_1x();
        let cell = |v: i32| ((v as f32 / self.s as f32).round() as i32).clamp(-max, max);
        IVec2::new(cell(d.x), cell(d.y))
    }

    // ---------------------------------------------------------------- the props ------

    fn prop(&mut self, prop: &ActivityProp) {
        match prop {
            ActivityProp::Crawlspace { lamp, peek } => {
                if let Some(at) = lamp {
                    self.lamp(*at);
                }
                if let Some(h) = peek {
                    self.hatch(h);
                }
            }
            ActivityProp::Dominoes {
                dominoes,
                bell,
                rightwards,
            } => {
                if let Some(bell) = bell {
                    self.bell(bell);
                }
                for d in dominoes {
                    self.domino(d, *rightwards);
                }
            }
            ActivityProp::GiftCapsule { pos, spin, open } => self.capsule(*pos, *spin, *open),
            ActivityProp::BowlingPins { pins } => {
                // The ones further back (higher on screen) first.
                let mut order: Vec<&Pin> = pins.iter().collect();
                order.sort_by_key(|p| p.pos.y);
                for pin in order {
                    self.pin(pin);
                }
            }
            ActivityProp::PressureBall {
                center,
                angle,
                inflate,
            } => self.ball(*center, *angle, *inflate),
            ActivityProp::PrivacyScreen {
                base,
                panels,
                wobble,
                crumbs,
            } => self.screen(*base, *panels, *wobble, crumbs),
            ActivityProp::BaseSixClock { center, text, peel } => {
                self.clock(*center, text, *peel);
            }
            ActivityProp::Jam {
                pads_at,
                spacing,
                pads,
                notes,
            } => self.jam(*pads_at, *spacing, pads, notes),
            ActivityProp::Sonar {
                center,
                rings,
                labels,
            } => self.sonar(*center, rings, labels),
            ActivityProp::FishingChain {
                tip,
                grip,
                hook,
                caught,
                waterline,
            } => {
                let first = self.layers.len();
                self.chain(*tip, *hook, *caught);
                if let Some(y) = waterline {
                    self.clip_from(first, y.saturating_add(RIM_1X * self.s));
                }
                self.rod(*grip, *tip);
            }
            ActivityProp::Tether {
                anchor,
                end,
                slack,
                bolts,
                sparks,
            } => {
                for b in bolts {
                    self.centred(bolt_art(unit(b.tight)), b.pos);
                }
                self.tether(*anchor, *end, *slack);
                self.sparks(sparks);
            }
            ActivityProp::ValetWands {
                left,
                right,
                glow,
                signal,
            } => {
                self.wand(left, *glow);
                self.wand(right, *glow);
                self.signal(left, right, *glow, *signal);
            }
            ActivityProp::TapeMeasure { from, to, label } => self.tape(*from, *to, label),
            ActivityProp::NightWatch {
                blanket,
                lantern,
                spread,
                glow,
                sparks,
            } => {
                self.blanket(*blanket, *spread);
                self.lantern(*lantern, *spread, *glow);
                self.sparks(sparks);
            }
        }
    }

    /// A hinged floor hatch, seen from the front and slightly above: the glowing seam, the
    /// dark mouth with light from below, and the lid (one leaf behind it, or two to the
    /// sides when Rocky himself has to fit through).
    fn hatch(&mut self, h: &HatchState) {
        let half = h.half_w.clamp(6, 120);
        let (open, seam) = (unit(h.open), unit(h.seam));
        if open <= 0.0 && seam <= 0.0 {
            return;
        }
        let (frame, frame_light, glass, glass_light) = match h.site {
            HatchSite::Taskbar => (VERDIGRIS, VERDIGRIS_LIGHT, XENONITE, XENONITE_LIGHT),
            HatchSite::Ship => (BRONZE, BRASS_LIGHT, TERRA, SANDSTONE),
        };
        let wide = half > TOOL_HATCH_HALF_1X;
        let reach = if wide { half + 4 } else { 4 };
        let up = if wide { half + 4 } else { 20 };
        let (w, hh) = ((half + reach) * 2 + 1, up + MOUTH_1X + 4);
        let mut c = Canvas::new(w as u32, hh as u32);
        let (cx, floor) = (half + reach, up);
        let depth = (MOUTH_1X as f32 * open).round() as i32;

        // Mouth: the far edge is a little shorter than the near one.
        for i in 0..depth {
            let inset = 3 - (3 * i) / MOUTH_1X;
            let (l, r) = (cx - half + inset, cx + half - inset);
            let wall = match i {
                0 => INK,
                1 | 2 => RUST,
                3 => SOOT,
                _ => INK,
            };
            for x in l..=r {
                c.blend_rgba(x, floor + i, wall, 255);
            }
            // Warm light from inside, brightest in the middle.
            if i >= 3 {
                let reach = (half - 6) * (i - 2) / (MOUTH_1X - 2);
                for x in cx - reach..=cx + reach {
                    if (x + i) % 2 == 0 {
                        c.blend_rgba(x, floor + i, faded(AMBER, 0.55 * open), 255);
                    }
                }
            }
            c.blend_rgba(l, floor + i, INK, 255);
            c.blend_rgba(r, floor + i, INK, 255);
        }

        // Frame: grows out from the middle while the seam is cut.
        let cut = (half as f32 * seam).round() as i32;
        if cut > 0 {
            let near = floor + depth;
            for x in cx - cut..=cx + cut {
                let glint = (x - cx).rem_euclid(9) == 4;
                let top = if glint { AMBER_HOT } else { frame_light };
                c.blend_rgba(x, near, faded(top, seam), 255);
                c.blend_rgba(x, near + 1, faded(frame, seam), 255);
                c.blend_rgba(x, near + 2, faded(INK, seam), 255);
            }
            for x in [cx - cut, cx + cut] {
                c.blend_rgba(x, near, faded(AMBER, seam), 255);
                c.blend_rgba(x, near + 1, faded(AMBER, seam), 255);
            }
        }
        if open > 0.0 {
            let f = floor as f32;
            if wide {
                let len = half as f32;
                // Past upright, so the leaves come to rest leaning outwards.
                let angle = open * 2.35;
                for side in [-1.0f32, 1.0] {
                    let hinge = cx as f32 + side * len;
                    let tip = (hinge - side * len * angle.cos(), f - len * angle.sin());
                    let d = (3.0 * side, 4.0);
                    let leaf = [
                        (hinge - d.0, f),
                        (tip.0 - d.0, tip.1),
                        (tip.0, tip.1 + d.1),
                        (hinge, f + d.1),
                    ];
                    panel(&mut c, &leaf, glass, glass_light, frame);
                }
            } else {
                let tall = 14.0 * (open * FRAC_PI_2).sin();
                let l = (cx - half + 3) as f32;
                let r = (cx + half - 3) as f32;
                let lean = 2.0 * open;
                let leaf = [(l, f), (l + lean, f - tall), (r - lean, f - tall), (r, f)];
                panel(&mut c, &leaf, glass, glass_light, frame);
            }
        }
        self.put(c, IVec2::new(cx, floor), h.pos);
    }

    /// Rocky's lamp, shining through the taskbar from below.
    fn lamp(&mut self, at: IVec2) {
        let mut c = Canvas::new(45, 23);
        glow(&mut c, IVec2::new(22, 11), 20, 10, AMBER, 0.55);
        c.fill_rect(IRect::new(20, 10, 25, 13), AMBER);
        c.fill_rect(IRect::new(21, 10, 24, 12), AMBER_HOT);
        self.put(c, IVec2::new(22, 11), at);
    }

    fn domino(&mut self, d: &Domino, rightwards: bool) {
        let side = if rightwards { 1 } else { -1 };
        let art = sprite(&art::DOMINO);
        let pivot = Vec2::new(if rightwards { 6.0 } else { 0.0 }, 16.0);
        let (turned, at) = rotated(&art, pivot, finite(d.tilt).clamp(0.0, 1.7) * side as f32);
        let (lit, at) = halo(&turned, at, faded(XENONITE, 0.35));
        self.put(lit, at, sane(d.pos) + IVec2::new(3 * side * self.s, 0));
    }

    /// A tiny bell hanging from its bronze stand.
    fn bell(&mut self, b: &Bell) {
        let mut stand = Canvas::new(15, 24);
        stand.fill_rect(IRect::new(1, 21, 14, 24), INK);
        stand.fill_rect(IRect::new(2, 22, 13, 23), BRONZE);
        stand.fill_rect(IRect::new(10, 2, 14, 22), INK);
        stand.fill_rect(IRect::new(11, 3, 13, 22), BRASS);
        stand.fill_rect(IRect::new(2, 1, 14, 4), INK);
        stand.fill_rect(IRect::new(3, 2, 13, 3), BRASS_LIGHT);
        self.put(stand, IVec2::new(7, 24), b.pos);
        let (turned, at) = rotated(
            &sprite(&art::BELL),
            Vec2::new(4.5, 0.0),
            finite(b.swing).clamp(-1.2, 1.2),
        );
        let (lit, at) = halo(&turned, at, faded(AMBER, 0.3));
        self.put(lit, at, sane(b.pos) - IVec2::new(2 * self.s, 20 * self.s));
    }

    fn capsule(&mut self, pos: IVec2, spin: f32, open: f32) {
        let open = unit(open);
        if open <= 0.0 {
            let art = sprite(&art::CAPSULE);
            let mid = Vec2::new(art.w as f32 / 2.0, art.h as f32 / 2.0);
            let (turned, at) = rotated(&art, mid, finite(spin));
            let (lit, at) = halo(&turned, at, faded(AMBER, 0.3));
            self.put(lit, at, pos);
            return;
        }
        // The lid swings up and over, light and a tiny star jump out.
        let mut c = Canvas::new(41, 41);
        glow(&mut c, IVec2::new(20, 15), 12, 12, AMBER, 0.6 * open);
        let mid = IVec2::new(20, 20);
        c.alpha_over(&sprite(&art::CAPSULE_BASE), mid - IVec2::new(5, 1));
        let (lid, at) = rotated(&sprite(&art::CAPSULE_LID), Vec2::new(0.0, 6.0), -1.9 * open);
        c.alpha_over(&lid, mid - IVec2::new(5, 0) - at);
        let star = IVec2::new(20, 18 - (11.0 * open) as i32);
        twinkle(&mut c, star, 3, AMBER_HOT, AMBER, open);
        twinkle(&mut c, star + IVec2::new(7, 4), 1, PAPER, AMBER, open);
        twinkle(&mut c, star + IVec2::new(-6, 6), 1, PAPER, AMBER, open);
        self.put(c, mid, pos);
    }

    fn pin(&mut self, p: &Pin) {
        let art = sprite(&art::PIN);
        let pivot = Vec2::new(3.5, 18.0);
        let (turned, at) = rotated(&art, pivot, finite(p.angle));
        self.put(turned, at, p.pos);
    }

    /// The geodesic Xenonite pressure ball: an icosahedron blown up to a sphere, rolling
    /// about the axis that points at the viewer.
    fn ball(&mut self, center: IVec2, angle: f32, inflate: f32) {
        let inflate = unit(inflate);
        let r = BALL_R_1X as f32 * inflate;
        if r < 3.0 {
            return;
        }
        let half = r.ceil() as i32 + 1;
        let mut c = Canvas::new((2 * half + 1) as u32, (2 * half + 1) as u32);
        for y in -half..=half {
            for x in -half..=half {
                let (nx, ny) = (x as f32 / r, y as f32 / r);
                let d = nx.hypot(ny);
                if d > 1.0 {
                    continue;
                }
                // Glass: clear in the middle, denser towards the rim, lit from the top left.
                let light = -0.6 * nx - 0.8 * ny;
                let tone = if light > 0.45 {
                    XENONITE_LIGHT
                } else if light < -0.5 {
                    XENONITE_SHADE
                } else {
                    XENONITE
                };
                let k = 0.16 + 0.34 * d.powi(4);
                c.blend_rgba(half + x, half + y, faded(tone, k), 255);
            }
        }
        let (verts, edges) = icosahedron();
        let (sin, cos) = finite(angle).rem_euclid(TAU).sin_cos();
        let seen: Vec<(Vec2, f32)> = verts
            .iter()
            .map(|&[x, y, z]| {
                // A fixed tilt towards the viewer, then the roll.
                let (y, z) = (y * 0.94 - z * 0.34, y * 0.34 + z * 0.94);
                let at = Vec2::new(x * cos - y * sin, x * sin + y * cos) * (r - 1.0);
                (at, z)
            })
            .collect();
        for back in [true, false] {
            for &(i, j) in &edges {
                let ((a, za), (b, zb)) = (seen[i], seen[j]);
                if (za + zb < 0.0) != back {
                    continue;
                }
                let colour = if back {
                    faded(XENONITE_SHADE, 0.45)
                } else {
                    faded(XENONITE_LIGHT, 0.85)
                };
                // Bulge the edge outwards onto the sphere.
                let mid = (a + b) * 0.5;
                let lift = (r - 1.0) / ((mid.x * mid.x + mid.y * mid.y).sqrt()).max(1.0);
                let mid = mid * (1.0 + 0.12 * (lift - 1.0).clamp(0.0, 1.0));
                let o = IVec2::new(half, half);
                c.draw_line(o + a.round(), o + mid.round(), colour);
                c.draw_line(o + mid.round(), o + b.round(), colour);
            }
            if !back {
                for (at, z) in &seen {
                    if *z > 0.0 {
                        let p = IVec2::new(half, half) + at.round();
                        c.fill_rect(IRect::from_xywh(p.x - 1, p.y - 1, 2, 2), AMBER);
                    }
                }
            }
        }
        circle(&mut c, IVec2::new(half, half), r, INK, 1.0);
        circle(
            &mut c,
            IVec2::new(half, half),
            r - 1.0,
            XENONITE_LIGHT,
            0.55,
        );
        // Two glints.
        let g = (r * 0.62) as i32;
        c.fill_rect(IRect::from_xywh(half - g, half - g, 5, 2), PAPER);
        c.fill_rect(IRect::from_xywh(half - g - 1, half - g + 3, 2, 3), PAPER);
        // It blows up from the floor.
        let floor = sane(center) + IVec2::new(0, BALL_R_1X * self.s);
        let up = (r * self.s as f32).round() as i32;
        self.put(c, IVec2::new(half, half), floor - IVec2::new(0, up));
    }

    /// Three folding panels of frosted Xenonite in bronze frames.
    fn screen(&mut self, base: IVec2, panels: f32, wobble: f32, crumbs: &[IVec2]) {
        let panels = finite(panels).clamp(0.0, 3.0);
        if panels <= 0.0 {
            return;
        }
        let full = SCREEN_W_1X / 3;
        let width = |k: f32| (unit(k) * full as f32).round() as i32;
        let mid = width(panels).max(5);
        let left = width(panels - 1.0);
        let right = width(panels - 2.0);
        let h = SCREEN_H_1X;
        let mut c = Canvas::new((SCREEN_W_1X + 10) as u32, (h + 4) as u32);
        let cx = (SCREEN_W_1X + 10) / 2;
        let x0 = cx - mid / 2;
        // The side panels fold towards the viewer: a little taller at the outer edge.
        if left > 0 {
            screen_panel(&mut c, x0 - left, left, h, true, Some(true));
        }
        if right > 0 {
            screen_panel(&mut c, x0 + mid, right, h, true, Some(false));
        }
        screen_panel(&mut c, x0, mid, h, false, None);
        if mid == full {
            c.alpha_over(&sprite(&art::NO_PEEKING), IVec2::new(cx - 8, 20));
        }
        let sway = (finite(wobble).clamp(-6.0, 6.0) * self.s as f32).round() as i32;
        self.put(c, IVec2::new(cx, h + 2), sane(base) + IVec2::new(sway, 0));
        for (i, at) in crumbs.iter().take(64).enumerate() {
            let mut crumb = Canvas::new(4, 4);
            crumb.fill_rect(IRect::new(0, 0, 4, 4), INK);
            let tone = [SAND_LIGHT, TERRA, VERDIGRIS_LIGHT][i % 3];
            crumb.fill_rect(IRect::new(1, 1, 3, 3), tone);
            self.centred(crumb, *at);
        }
    }

    /// The corrected clock: amber Eridian digits on a bronze plate.
    fn clock(&mut self, center: IVec2, text: &str, peel: f32) {
        let peel = unit(peel);
        let (w, h) = (CLOCK_W_1X, CLOCK_H_1X);
        let mut c = Canvas::new(w as u32, h as u32);
        c.rounded_rect(IRect::new(0, 0, w, h), 2, BRASS, Some(INK));
        c.fill_rect(IRect::new(2, 1, w - 2, 2), BRASS_LIGHT);
        c.fill_rect(IRect::new(2, h - 2, w - 2, h - 1), BRONZE_DARK);
        c.fill_rect(IRect::new(3, 3, w - 3, h - 3), INK);
        c.fill_rect(IRect::new(4, 4, w - 4, h - 4), VERDIGRIS_DEEP);
        let glyphs: Vec<Canvas> = text.chars().take(9).filter_map(digit).collect();
        let wide: i32 = glyphs.iter().map(|g| g.w as i32 + 1).sum::<i32>() - 1;
        let mut x = (w - wide) / 2;
        for g in &glyphs {
            c.alpha_over(g, IVec2::new(x, (h - g.h as i32) / 2));
            x += g.w as i32 + 1;
        }
        if peel <= 0.0 {
            self.centred(c, center);
            return;
        }
        // The lower left corner curls up as he pulls it off.
        let curl = (peel.min(0.5) * 2.0 * 10.0).round() as i32;
        for i in 0..curl {
            for j in 0..curl - i {
                c.put(i, h - 1 - j, [0; 4]);
            }
            let (x, y) = (i, h - 1 - (curl - i));
            c.blend_rgba(x, y, INK, 255);
            c.blend_rgba(x + 1, y, BRASS_LIGHT, 255);
            c.blend_rgba(x + 2, y, BRASS, 255);
        }
        let mid = Vec2::new(w as f32 / 2.0, h as f32 / 2.0);
        let (turned, at) = rotated(&c, mid, -0.22 * peel);
        self.put(turned, at, center);
    }

    /// The taskbar lights up where his five claws tap, and the chords float away.
    fn jam(&mut self, at: IVec2, spacing: i32, pads: &[f32; 5], notes: &[Note]) {
        for (i, &k) in pads.iter().enumerate() {
            let k = unit(k);
            if k <= 0.02 {
                continue;
            }
            let voice = VOICES[i % VOICES.len()];
            let mut c = Canvas::new(27, 27);
            let o = IVec2::new(13, 20);
            glow(&mut c, o, 12, 6, voice, 0.75 * k);
            c.fill_rect(IRect::new(8, 19, 19, 21), faded(voice, k));
            c.fill_rect(IRect::new(10, 19, 17, 20), faded(PAPER, k));
            // Bars of light, as tall as the hit was hard.
            let tall = (12.0 * k) as i32;
            for (x, part) in [(9, 2), (13, 1), (17, 2)] {
                let top = 18 - tall / part;
                c.fill_rect(IRect::new(x, top, x + 1, 19), faded(voice, 0.8 * k));
            }
            let step = IVec2::new(spacing.clamp(0, 1_024) * i as i32, 0);
            self.put(c, o, sane(at) + step);
        }
        for n in notes.iter().take(64) {
            let left = 1.0 - unit(n.age);
            if left <= 0.0 {
                continue;
            }
            let map: &[&str] = match n.voice % 3 {
                0 => &art::NOTE_EIGHTH,
                1 => &art::NOTE_BEAM,
                _ => &art::NOTE_HALF,
            };
            let voice = VOICES[usize::from(n.voice) % VOICES.len()];
            let mut c = tinted(map, voice);
            c.fade((255.0 * (left * 2.0).min(1.0)) as u8);
            self.centred(c, n.pos);
        }
    }

    fn sonar(&mut self, center: IVec2, rings: &[SonarRing], labels: &[SonarLabel]) {
        for ring in rings.iter().take(24) {
            let r = (ring.radius / self.s).clamp(0, self.max_1x() / 4);
            let k = unit(ring.strength);
            if r < 2 || k <= 0.0 {
                continue;
            }
            let half = r + 2;
            let side = (2 * half + 1) as u32;
            let mut c = Canvas::new(side, side);
            let o = IVec2::new(half, half);
            circle(&mut c, o, r as f32 + 1.0, VERDIGRIS_DARK, 0.55 * k);
            circle(&mut c, o, r as f32, XENONITE_LIGHT, 0.9 * k);
            circle(&mut c, o, r as f32 - 1.0, XENONITE, 0.55 * k);
            circle(&mut c, o, r as f32 - 4.0, XENONITE, 0.25 * k);
            self.put(c, o, center);
        }
        for label in labels.iter().take(16) {
            let mut c = plate(&label.text, VERDIGRIS_LIGHT, VERDIGRIS);
            c.fade((255.0 * unit(label.strength)) as u8);
            self.centred(c, label.pos);
        }
    }

    fn chain(&mut self, tip: IVec2, hook: IVec2, caught: Option<Catch>) {
        let d = self.cells(sane(hook) - sane(tip));
        let len = (d.x as f32).hypot(d.y as f32).max(1.0);
        let pad = 4;
        let (o, size) = span_box(d, pad);
        let mut c = Canvas::new(size.x as u32, size.y as u32);
        let links = (len / 4.0).ceil() as i32;
        for i in 0..links {
            let t = (i as f32 * 4.0 + 1.5) / len;
            let p = o + (d.as_vec2() * t.min(1.0)).round();
            if i % 2 == 0 {
                // A link seen from the front...
                c.fill_rect(IRect::from_xywh(p.x - 2, p.y - 2, 4, 5), INK);
                c.fill_rect(IRect::from_xywh(p.x - 1, p.y - 1, 2, 3), XENONITE_LIGHT);
                c.set_rect(IRect::from_xywh(p.x, p.y, 1, 1), premul(VERDIGRIS_DEEP));
            } else {
                // ...and one from its side.
                c.fill_rect(IRect::from_xywh(p.x - 1, p.y - 2, 3, 5), INK);
                c.fill_rect(IRect::from_xywh(p.x, p.y - 2, 1, 5), XENONITE);
            }
        }
        self.put(c, o, tip);
        let hook_art = sprite(&art::HOOK);
        self.put(hook_art, IVec2::new(4, 0), hook);
        if let Some(caught) = caught {
            let art = match caught {
                Catch::Wrench => item_art(CarriedItem::Wrench),
                Catch::LostPixel => item_art(CarriedItem::LostPixel),
                Catch::Astrophage => item_art(CarriedItem::Astrophage),
                Catch::Cursor => sprite(&art::CURSOR),
            };
            let top = IVec2::new(art.w as i32 / 2, 0);
            self.put(art, top, sane(hook) + IVec2::new(0, 7 * self.s));
        }
    }

    /// The fishing rod: a bent bronze pole with a reel.
    fn rod(&mut self, grip: IVec2, tip: IVec2) {
        let d = self.cells(sane(tip) - sane(grip));
        let (o, size) = span_box(d, 6);
        let mut m = Mask::new(size.x as u32, size.y as u32);
        let mid = o + (d.as_vec2() * 0.55).round() - IVec2::new(0, 2);
        m.line(o, mid);
        m.line(mid, o + d);
        let mut c = Canvas::new(size.x as u32, size.y as u32);
        m.dilate().paint(&mut c, IVec2::ZERO, INK);
        m.paint(&mut c, IVec2::ZERO, BRASS);
        c.fill_rect(IRect::from_xywh(o.x - 3, o.y - 1, 6, 5), INK);
        c.fill_rect(IRect::from_xywh(o.x - 2, o.y, 4, 3), SANDSTONE);
        c.fill_rect(IRect::from_xywh(o.x - 1, o.y + 1, 2, 1), INK);
        let end = o + d;
        c.fill_rect(IRect::from_xywh(end.x - 1, end.y - 1, 3, 3), AMBER);
        self.put(c, o, grip);
    }

    fn tether(&mut self, anchor: IVec2, end: IVec2, slack: f32) {
        let d = self.cells(sane(end) - sane(anchor));
        let sag = (finite(slack) / self.s as f32).clamp(0.0, 200.0);
        let pad = 6;
        let (o, mut size) = span_box(d, pad);
        size.y += sag.ceil() as i32;
        let mut m = Mask::new(size.x as u32, size.y as u32);
        let steps = 24;
        let at = |i: i32| {
            let t = i as f32 / steps as f32;
            let p = d.as_vec2() * t + Vec2::new(0.0, 4.0 * sag * t * (1.0 - t));
            o + p.round()
        };
        for i in 0..steps {
            m.line(at(i), at(i + 1));
        }
        let mut c = Canvas::new(size.x as u32, size.y as u32);
        m.dilate()
            .dilate()
            .paint(&mut c, IVec2::ZERO, faded(XENONITE, 0.22));
        m.dilate().paint(&mut c, IVec2::ZERO, VERDIGRIS_DEEP);
        for i in 0..steps {
            // Light runs along the cable.
            let tone = if i % 4 == 0 { AMBER } else { XENONITE_LIGHT };
            c.draw_line(at(i), at(i + 1), tone);
        }
        // The clip on the hull, and the one on his harness.
        for p in [o, o + d] {
            c.fill_rect(IRect::from_xywh(p.x - 3, p.y - 3, 6, 6), INK);
            c.fill_rect(IRect::from_xywh(p.x - 2, p.y - 2, 4, 4), BRASS);
            c.fill_rect(IRect::from_xywh(p.x - 1, p.y - 1, 2, 2), AMBER_HOT);
        }
        self.put(c, o, anchor);
    }

    fn sparks(&mut self, sparks: &[Spark]) {
        for sp in sparks.iter().take(128) {
            let k = unit(sp.heat);
            if k <= 0.0 {
                continue;
            }
            let mut c = Canvas::new(11, 11);
            let o = IVec2::new(5, 5);
            glow(&mut c, o, 5, 5, AMBER, 0.5 * k);
            twinkle(&mut c, o, if k > 0.5 { 2 } else { 1 }, AMBER_HOT, AMBER, k);
            self.put(c, o, sp.pos);
        }
    }

    fn wand(&mut self, w: &Wand, glow_k: f32) {
        let lit = unit(glow_k);
        let mut c = Canvas::new(7, 26);
        c.fill_rect(IRect::new(2, 19, 5, 26), INK);
        c.fill_rect(IRect::new(3, 19, 4, 25), BRONZE);
        c.rounded_rect(IRect::new(1, 1, 6, 20), 1, CLAY, Some(INK));
        if lit > 0.0 {
            c.fill_rect(IRect::new(2, 2, 5, 19), faded(AMBER, lit));
            c.fill_rect(IRect::new(3, 3, 4, 18), faded(AMBER_HOT, lit));
        }
        let (turned, at) = rotated(&c, Vec2::new(3.5, 23.0), finite(w.angle));
        let (near, at) = halo(&turned, at, faded(AMBER, 0.45 * lit));
        let (far, at) = halo(&near, at, faded(AMBER, 0.2 * lit));
        self.put(far, at, w.grip);
    }

    /// Chevrons (or a cross) of light over the valet's head, for pilots who look away.
    fn signal(&mut self, left: &Wand, right: &Wand, glow_k: f32, signal: ValetSignal) {
        let k = unit(glow_k);
        let map: &[&str] = match signal {
            ValetSignal::Left => &art::CHEVRON_LEFT,
            ValetSignal::Right => &art::CHEVRON_RIGHT,
            ValetSignal::Stop => &art::CROSS,
        };
        let mut c = tinted(map, AMBER);
        c.fade((255.0 * k * 0.9) as u8);
        let mid = IVec2::new(
            (sane(left.grip).x + sane(right.grip).x) / 2,
            sane(left.grip).y.min(sane(right.grip).y) - 30 * self.s,
        );
        self.centred(c, mid);
    }

    /// The tape runs from its case on the floor up to the ship's keel.
    fn tape(&mut self, from: IVec2, to: IVec2, label: &str) {
        let from = sane(from);
        let d = self.cells(sane(to) - from);
        let len = (-d.y).max(0);
        let mut c = Canvas::new(9, (len + 4) as u32);
        let top = 2;
        c.fill_rect(IRect::new(2, top, 7, top + len), INK);
        c.fill_rect(IRect::new(3, top, 6, top + len), TAPE);
        for y in 0..len {
            if y % 4 == 0 {
                let w = if y % 24 == 0 { 3 } else { 1 };
                c.fill_rect(IRect::new(3, top + len - y, 3 + w, top + len - y + 1), INK);
            }
        }
        c.fill_rect(IRect::new(1, 0, 8, 3), INK);
        c.fill_rect(IRect::new(2, 1, 7, 2), STONE_LIGHT);
        self.put(
            c,
            IVec2::new(4, top + len),
            from - IVec2::new(0, 6 * self.s),
        );
        self.standing(sprite(&art::TAPE_CASE), from);
        if !label.is_empty() {
            let text = plate(label, AMBER_HOT, BRASS);
            let mid = from + IVec2::new(0, d.y * self.s / 2);
            let aside = (text.w as i32 / 2 + 8) * self.s;
            self.centred(text, mid + IVec2::new(aside, 0));
        }
    }

    /// A woven blanket: rolled up, then spread over the taskbar's edge.
    fn blanket(&mut self, at: IVec2, spread: f32) {
        let spread = unit(spread);
        if spread <= 0.0 {
            return;
        }
        let flat = (spread * 70.0) as i32;
        let roll = 4 + ((1.0 - spread) * 8.0) as i32;
        let mut c = Canvas::new(92, 16);
        let left = 46 - (flat + roll) / 2;
        let floor = 14;
        for x in 0..flat {
            let tone = match x % 12 {
                0 | 1 => AMBER,
                2..=5 => VERDIGRIS,
                6 | 7 => BRASS_LIGHT,
                _ => TERRA,
            };
            c.blend_rgba(left + x, floor - 5, INK, 255);
            c.fill_rect(IRect::from_xywh(left + x, floor - 4, 1, 4), tone);
            if (x / 2) % 2 == 0 {
                c.fill_rect(IRect::from_xywh(left + x, floor - 2, 1, 1), SOOT);
            }
            c.blend_rgba(left + x, floor, INK, 255);
            // Fringe over the edge.
            if x % 3 == 0 {
                c.blend_rgba(left + x, floor + 1, BRASS, 255);
            }
        }
        // What is still rolled up.
        if spread < 1.0 {
            let o = IVec2::new(left + flat + roll / 2, floor - roll / 2);
            disc(&mut c, o, roll as f32 / 2.0 + 1.0, INK);
            disc(&mut c, o, roll as f32 / 2.0, TERRA);
            disc(&mut c, o, roll as f32 / 4.0, AMBER);
        }
        self.put(c, IVec2::new(46, floor), at);
    }

    fn lantern(&mut self, at: IVec2, spread: f32, lit: f32) {
        if unit(spread) <= 0.0 {
            return;
        }
        let lit = unit(lit);
        if lit > 0.0 {
            let mut c = Canvas::new(109, 85);
            let o = IVec2::new(54, 42);
            glow(&mut c, o, 52, 40, AMBER, 0.34 * lit);
            glow(&mut c, o, 26, 22, AMBER_HOT, 0.3 * lit);
            self.put(c, o, sane(at) - IVec2::new(0, 9 * self.s));
        }
        let mut lamp = sprite(&art::LANTERN);
        if lit < 1.0 {
            let pane = IRect::new(4, 6, 9, 12);
            lamp.fill_rect(pane, faded(VERDIGRIS_DEEP, 0.85 * (1.0 - lit)));
        }
        self.standing(lamp, at);
    }
}

// --------------------------------------------------------------------------------------
// Drawing helpers
// --------------------------------------------------------------------------------------

/// Colours of the five claws (and of their notes).
const VOICES: [Rgba; 5] = [
    AMBER,
    XENONITE_LIGHT,
    SAND_LIGHT,
    VERDIGRIS_LIGHT,
    AMBER_HOT,
];

/// Palette of the character maps in [`art`].
fn paint(ch: char) -> Option<Rgba> {
    Some(match ch {
        'k' => INK,
        'n' => SOOT,
        'g' => GRANITE,
        's' => STONE,
        'S' => STONE_LIGHT,
        'm' => RUST,
        'b' => CLAY,
        'c' => TERRA,
        'o' => SANDSTONE,
        'a' => SAND_LIGHT,
        'D' => BRONZE_DARK,
        'B' => BRONZE,
        'y' => BRASS,
        'Y' => BRASS_LIGHT,
        'd' => VERDIGRIS_DARK,
        't' => VERDIGRIS,
        'T' => VERDIGRIS_LIGHT,
        'x' => XENONITE,
        'X' => XENONITE_LIGHT,
        'z' => XENONITE_SHADE,
        'e' => AMBER,
        'E' => AMBER_HOT,
        'w' => PAPER,
        'f' => TAPE,
        _ => return None,
    })
}

fn sprite(map: &[&str]) -> Canvas {
    draw_map(map, paint)
}

/// A map whose `e` cells take `rgba`.
fn tinted(map: &[&str], rgba: Rgba) -> Canvas {
    draw_map(map, |ch| if ch == 'e' { Some(rgba) } else { paint(ch) })
}

fn draw_map(map: &[&str], colour: impl Fn(char) -> Option<Rgba>) -> Canvas {
    let w = map.iter().map(|row| row.len()).max().unwrap_or(0);
    let mut c = Canvas::new(w as u32, map.len() as u32);
    for (y, row) in map.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            if let Some(rgba) = colour(ch) {
                c.put(x as i32, y as i32, premul(rgba));
            }
        }
    }
    c
}

fn crop(src: &Canvas, r: IRect) -> Canvas {
    let mut c = Canvas::new(r.width() as u32, r.height() as u32);
    for y in 0..r.height() {
        for x in 0..r.width() {
            c.put(x, y, src.pixel(r.left + x, r.top + y));
        }
    }
    c
}

/// `src` turned clockwise by `angle` about `pivot` (cells, fractions allowed), sampled like
/// pixel art. Returns the canvas and the cell the pivot ended up at.
fn rotated(src: &Canvas, pivot: Vec2, angle: f32) -> (Canvas, IVec2) {
    if angle == 0.0 {
        return (src.clone(), pivot.round());
    }
    let (w, h) = (src.w as f32, src.h as f32);
    let reach = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)]
        .into_iter()
        .map(|(x, y)| (x - pivot.x).hypot(y - pivot.y))
        .fold(0.0, f32::max)
        .ceil() as i32
        + 1;
    let mut c = Canvas::new(2 * reach as u32, 2 * reach as u32);
    let (sin, cos) = angle.sin_cos();
    for y in -reach..reach {
        for x in -reach..reach {
            let (dx, dy) = (x as f32 + 0.5, y as f32 + 0.5);
            let sx = dx * cos + dy * sin + pivot.x;
            let sy = -dx * sin + dy * cos + pivot.y;
            let p = src.pixel(sx.floor() as i32, sy.floor() as i32);
            if p[3] != 0 {
                c.put(x + reach, y + reach, p);
            }
        }
    }
    (c, IVec2::new(reach, reach))
}

/// `src` with a one-cell glow around it; the pivot moves along.
fn halo(src: &Canvas, pivot: IVec2, rgba: Rgba) -> (Canvas, IVec2) {
    let (w, h) = (src.w + 2, src.h + 2);
    let mut m = Mask::new(w, h);
    for y in 0..src.h as i32 {
        for x in 0..src.w as i32 {
            m.set(x + 1, y + 1, src.alpha(x, y) != 0);
        }
    }
    let mut ring = m.dilate();
    ring.subtract(&m);
    let mut c = Canvas::new(w, h);
    ring.paint(&mut c, IVec2::ZERO, rgba);
    c.alpha_over(src, IVec2::new(1, 1));
    (c, pivot + IVec2::new(1, 1))
}

/// A soft elliptical light in four steps, like the sprites' glows.
fn glow(c: &mut Canvas, o: IVec2, rx: i32, ry: i32, rgba: Rgba, k: f32) {
    for y in -ry..=ry {
        for x in -rx..=rx {
            let d = (x as f32 / rx as f32).hypot(y as f32 / ry as f32);
            let level = match d {
                d if d < 0.35 => 0.8,
                d if d < 0.6 => 0.5,
                d if d < 0.82 => 0.28,
                d if d <= 1.0 => 0.12,
                _ => continue,
            };
            c.blend_rgba(o.x + x, o.y + y, faded(rgba, level * k), 255);
        }
    }
}

/// A one-cell circle outline.
fn circle(c: &mut Canvas, o: IVec2, r: f32, rgba: Rgba, k: f32) {
    if r < 1.0 {
        return;
    }
    let rgba = faded(rgba, k);
    // Every cell whose centre is within half a cell of the true circle.
    let reach = r.ceil() as i32;
    for y in -reach..=reach {
        let inner = (r - 0.5).powi(2) - (y * y) as f32;
        let outer = (r + 0.5).powi(2) - (y * y) as f32;
        if outer < 0.0 {
            continue;
        }
        let x1 = outer.sqrt() as i32;
        let x0 = inner.max(0.0).sqrt().ceil() as i32;
        for x in x0.min(x1)..=x1 {
            c.blend_rgba(o.x + x, o.y + y, rgba, 255);
            if x != 0 {
                c.blend_rgba(o.x - x, o.y + y, rgba, 255);
            }
        }
    }
}

fn disc(c: &mut Canvas, o: IVec2, r: f32, rgba: Rgba) {
    let reach = r.ceil() as i32;
    for y in -reach..=reach {
        for x in -reach..=reach {
            if (x as f32).hypot(y as f32) <= r {
                c.blend_rgba(o.x + x, o.y + y, rgba, 255);
            }
        }
    }
}

/// A four-pointed star.
fn twinkle(c: &mut Canvas, o: IVec2, arm: i32, hot: Rgba, warm: Rgba, k: f32) {
    for i in -arm..=arm {
        let tone = faded(if i == 0 { hot } else { warm }, k);
        c.blend_rgba(o.x + i, o.y, tone, 255);
        if i != 0 {
            c.blend_rgba(o.x, o.y + i, tone, 255);
        }
    }
}

/// Fill a convex quad as a framed pane of glass: outline, frame, glass, one glint.
fn panel(c: &mut Canvas, quad: &[(f32, f32); 4], glass: Rgba, light: Rgba, frame: Rgba) {
    let mut m = Mask::new(c.w, c.h);
    for y in 0..c.h as i32 {
        let cy = y as f32 + 0.5;
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..4 {
            let ((x0, y0), (x1, y1)) = (quad[i], quad[(i + 1) % 4]);
            if (y0 <= cy) != (y1 <= cy) {
                let x = x0 + (cy - y0) / (y1 - y0) * (x1 - x0);
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
        if lo <= hi {
            m.fill_span(y, lo.round() as i32, hi.round() as i32 + 1);
        }
    }
    // The edges too, so that a lid seen exactly from its side is still there.
    for i in 0..4 {
        let cell = |(x, y): (f32, f32)| IVec2::new(x.round() as i32, y.round() as i32);
        m.line(cell(quad[i]), cell(quad[(i + 1) % 4]));
    }
    let edge = m.outline();
    let mut inner = m.clone();
    inner.subtract(&edge);
    let rim = inner.outline();
    inner.subtract(&rim);
    edge.paint(c, IVec2::ZERO, INK);
    rim.paint(c, IVec2::ZERO, frame);
    for y in 0..c.h as i32 {
        for x in 0..c.w as i32 {
            if inner.get(x, y) {
                let tone = if (x + y).rem_euclid(13) < 2 {
                    light
                } else {
                    glass
                };
                c.blend_rgba(x, y, tone, 255);
            }
        }
    }
}

/// One panel of the privacy screen. `folded` side panels are shaded and slanted: `Some(true)`
/// leans to the left.
fn screen_panel(c: &mut Canvas, x: i32, w: i32, h: i32, side: bool, slant: Option<bool>) {
    const TOP: i32 = 4;
    for i in 0..w {
        let rise = match slant {
            Some(true) => 2 - 2 * i / w.max(1),
            Some(false) => 2 * i / w.max(1),
            None => 0,
        };
        let top = TOP - rise;
        let bottom = h + 2 - (2 - rise).min(2);
        let edge = i == 0 || i == w - 1;
        for y in top..bottom {
            let rim = i == 1 || i == w - 2 || y == top + 1 || y == bottom - 2;
            let ends = y == top || y == bottom - 1;
            let rgba = if edge || ends {
                INK
            } else if rim {
                if i == 1 || y == top + 1 {
                    BRASS
                } else {
                    BRONZE
                }
            } else {
                // Frosted glass with a woven hexagon pattern; dense, or it would be no use.
                let (u, v) = (i.rem_euclid(8), (y - top).rem_euclid(12));
                let weave = matches!(
                    (u, v),
                    (0, 3..=8) | (1 | 7, 2 | 9) | (2 | 6, 1 | 10) | (3 | 5, 0 | 11) | (4, 0 | 11)
                );
                if weave {
                    if side { VERDIGRIS_DARK } else { VERDIGRIS }
                } else if side {
                    VERDIGRIS_DEEP
                } else {
                    VERDIGRIS_DARK
                }
            };
            c.blend_rgba(x + i, y, rgba, 255);
        }
    }
}

/// The box around a span of `d` cells with `pad` around it: where its start is, and the size.
fn span_box(d: IVec2, pad: i32) -> (IVec2, IVec2) {
    let o = IVec2::new(pad - d.x.min(0), pad - d.y.min(0));
    let size = IVec2::new(d.x.abs() + 2 * pad + 1, d.y.abs() + 2 * pad + 1);
    (o, size)
}

/// Twelve corners on the unit sphere and the thirty edges between neighbours.
fn icosahedron() -> ([[f32; 3]; 12], Vec<(usize, usize)>) {
    // 1 and the golden ratio, normalized.
    const A: f32 = 0.525_731_1;
    const B: f32 = 0.850_650_8;
    let verts = [
        [-A, B, 0.0],
        [A, B, 0.0],
        [-A, -B, 0.0],
        [A, -B, 0.0],
        [0.0, -A, B],
        [0.0, A, B],
        [0.0, -A, -B],
        [0.0, A, -B],
        [B, 0.0, -A],
        [B, 0.0, A],
        [-B, 0.0, -A],
        [-B, 0.0, A],
    ];
    let mut edges = Vec::with_capacity(30);
    for i in 0..12 {
        for j in i + 1..12 {
            let d: f32 = (0..3).map(|k| (verts[i][k] - verts[j][k]).powi(2)).sum();
            if d < 1.2 {
                edges.push((i, j));
            }
        }
    }
    (verts, edges)
}

/// A loose hull bolt sticks out crooked; a tight one sits flush and shines.
fn bolt_art(tight: f32) -> Canvas {
    let mut c = sprite(&art::BOLT);
    if tight < 1.0 {
        let mid = Vec2::new(c.w as f32 / 2.0, c.h as f32 / 2.0);
        c = rotated(&c, mid, 0.7 + tight * TAU).0;
    } else {
        let o = IVec2::new(c.w as i32 / 2, c.h as i32 / 2);
        c.blend_rgba(o.x - 2, o.y - 2, PAPER, 255);
    }
    c
}

/// Rocky's base-6 digits (and the colon), amber.
fn digit(ch: char) -> Option<Canvas> {
    let map: &[&str] = match ch {
        '0'..='5' => &art::DIGITS[ch as usize - '0' as usize],
        ':' => &art::COLON,
        _ => return None,
    };
    Some(draw_map(map, |c| (c == 'a').then_some(AMBER)))
}

// --------------------------------------------------------------------------------------
// Labels
// --------------------------------------------------------------------------------------

/// `text` (shown in capitals) on a small dark plate.
fn plate(text: &str, ink: Rgba, border: Rgba) -> Canvas {
    let glyphs: Vec<[u8; 5]> = text.chars().take(40).map(glyph).collect();
    let w = glyphs.len() as i32 * 6 - 1 + 8;
    let mut c = Canvas::new(w.max(9) as u32, 13);
    let r = c.rect();
    c.rounded_rect(r, 2, [INK[0], INK[1], INK[2], 0xE0], Some(border));
    for (i, columns) in glyphs.iter().enumerate() {
        for (x, bits) in columns.iter().enumerate() {
            for y in 0..7 {
                if bits >> y & 1 == 1 {
                    c.blend_rgba(4 + i as i32 * 6 + x as i32, 3 + y, ink, 255);
                }
            }
        }
    }
    c
}

/// A 5 x 7 pixel glyph as five columns, lowest bit on top.
fn glyph(ch: char) -> [u8; 5] {
    match ch.to_ascii_uppercase() {
        ' ' => [0; 5],
        '!' => [0x00, 0x00, 0x5F, 0x00, 0x00],
        '\'' => [0x00, 0x08, 0x07, 0x03, 0x00],
        '+' => [0x08, 0x08, 0x3E, 0x08, 0x08],
        ',' => [0x00, 0x50, 0x30, 0x00, 0x00],
        '-' => [0x08; 5],
        '.' => [0x00, 0x60, 0x60, 0x00, 0x00],
        ':' => [0x00, 0x36, 0x36, 0x00, 0x00],
        '0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
        '1' => [0x00, 0x42, 0x7F, 0x40, 0x00],
        '2' => [0x72, 0x49, 0x49, 0x49, 0x46],
        '3' => [0x21, 0x41, 0x49, 0x4D, 0x33],
        '4' => [0x18, 0x14, 0x12, 0x7F, 0x10],
        '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
        '6' => [0x3C, 0x4A, 0x49, 0x49, 0x31],
        '7' => [0x41, 0x21, 0x11, 0x09, 0x07],
        '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
        '9' => [0x46, 0x49, 0x49, 0x29, 0x1E],
        'A' => [0x7C, 0x12, 0x11, 0x12, 0x7C],
        'B' => [0x7F, 0x49, 0x49, 0x49, 0x36],
        'C' => [0x3E, 0x41, 0x41, 0x41, 0x22],
        'D' => [0x7F, 0x41, 0x41, 0x41, 0x3E],
        'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
        'F' => [0x7F, 0x09, 0x09, 0x09, 0x01],
        'G' => [0x3E, 0x41, 0x41, 0x51, 0x73],
        'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
        'I' => [0x00, 0x41, 0x7F, 0x41, 0x00],
        'J' => [0x20, 0x40, 0x41, 0x3F, 0x01],
        'K' => [0x7F, 0x08, 0x14, 0x22, 0x41],
        'L' => [0x7F, 0x40, 0x40, 0x40, 0x40],
        'M' => [0x7F, 0x02, 0x1C, 0x02, 0x7F],
        'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
        'O' => [0x3E, 0x41, 0x41, 0x41, 0x3E],
        'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
        'Q' => [0x3E, 0x41, 0x51, 0x21, 0x5E],
        'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
        'S' => [0x26, 0x49, 0x49, 0x49, 0x32],
        'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
        'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
        'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
        'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
        'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
        'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
        _ => [0x02, 0x01, 0x59, 0x09, 0x06],
    }
}

// --------------------------------------------------------------------------------------
// Art
// --------------------------------------------------------------------------------------

fn item_art(item: CarriedItem) -> Canvas {
    let map: &[&str] = match item {
        CarriedItem::Domino => &art::DOMINO,
        CarriedItem::DominoBox => &art::DOMINO_BOX,
        CarriedItem::Bell => &art::BELL,
        CarriedItem::GiftCapsule => &art::CAPSULE,
        CarriedItem::EmptyCapsule => &art::CAPSULE_EMPTY,
        CarriedItem::BowlingKit => &art::BOWLING_KIT,
        CarriedItem::FoldedBall => &art::FOLDED_BALL,
        CarriedItem::PrivacyScreen => &art::FOLDED_SCREEN,
        CarriedItem::ClockPlate => &art::CLOCK_PLATE,
        CarriedItem::ChainCoil => &art::CHAIN_COIL,
        CarriedItem::TetherKit => &art::TETHER_KIT,
        CarriedItem::ValetKit => &art::VALET_KIT,
        CarriedItem::Lantern => &art::LANTERN_KIT,
        CarriedItem::Screw => &art::SCREW,
        CarriedItem::Sock => &art::SOCK,
        CarriedItem::Cookie => &art::COOKIE,
        CarriedItem::LostPixel => &art::PIXEL,
        CarriedItem::DustBunny => &art::DUST,
        CarriedItem::Wrench => &art::WRENCH,
        CarriedItem::Astrophage => &art::ASTROPHAGE,
    };
    sprite(map)
}

/// Character maps (see [`paint`]); `.` is transparent.
#[rustfmt::skip]
mod art {
    pub const DOMINO: [&str; 16] = [
        "kkkkkk", "kXxxzk", "kXExzk", "kXxxzk", "kXxEzk", "kXxxzk", "kXxxzk", "kzzzzk",
        "kXxxzk", "kXExzk", "kXxxzk", "kXxxzk", "kXxEzk", "kXxxzk", "kXxxzk", "kkkkkk",
    ];
    pub const DOMINO_BOX: [&str; 13] = [
        "..kkkkkkkkkkkkk..",
        "..kXzkXzkXzkXzk..",
        "..kExkxEkExkxEk..",
        "..kXzkXzkXzkXzk..",
        "..kxEkExkxEkExk..",
        "kkkkkkkkkkkkkkkkk",
        "kYYYyyyyyyyyyyyBk",
        "kyaaaaaakaaaaacBk",
        "kyaoooookooooocBk",
        "kyaoooekEkeooocBk",
        "kyccccckkkcccccBk",
        "kBBBBBBBBBBBBBBDk",
        "kkkkkkkkkkkkkkkkk",
    ];
    pub const BELL: [&str; 10] = [
        "....k....", "...kek...", "..kXxzk..", "..kXxzk..", ".kXxxxzk.",
        ".kXxxxzk.", ".kXxxxzk.", "keeeeeeek", "kkkkkkkkk", "...kEk...",
    ];
    pub const CAPSULE: [&str; 13] = [
        "...ee.ee...",
        "...eEeEe...",
        "..kkkekkk..",
        ".kXXxexxxk.",
        "kXXxxexxxzk",
        "kXxxxexxxzk",
        "keeeeEeeeek",
        "kxxxxexxxzk",
        "kxxxxexxxzk",
        "kxxxxexxzzk",
        ".kxxxexzzk.",
        "..kkkkkkk..",
        "...........",
    ];
    pub const CAPSULE_LID: [&str; 6] = [
        "..kkkkkkk..",
        ".kXXxexxxk.",
        "kXXxxexxxzk",
        "kXxxxexxxzk",
        "keeeeEeeeek",
        "kkkkkkkkkkk",
    ];
    pub const CAPSULE_BASE: [&str; 7] = [
        "kkkkkkkkkkk",
        "kEEEEEEEEEk",
        "kxxxxexxxzk",
        "kxxxxexxxzk",
        "kxxxxexxzzk",
        ".kxxxexzzk.",
        "..kkkkkkk..",
    ];
    pub const CAPSULE_EMPTY: [&str; 12] = [
        "..kkkkkkk..",
        ".kXXxexxxk.",
        "kXxxxexxxzk",
        "kkkkkkkkkkk",
        "k.........k",
        "kkkkkkkkkkk",
        "knnnnnnnnnk",
        "kxxxxexxxzk",
        "kxxxxexxxzk",
        "kxxxxexxzzk",
        ".kxxxexzzk.",
        "..kkkkkkk..",
    ];
    pub const BOWLING_KIT: [&str; 14] = [
        "...kk...kk...kk..",
        "..kXzk.kXzk.kXzk.",
        "..keek.keek.keek.",
        "..kXzk.kXzk.kXzk.",
        ".kXxxzkXxxzkXxxzk",
        ".kXxxzkXxxzkXxxzk",
        "kkkkkkkkkkkkkkkkk",
        "kYYYyyyyyyyyyyyBk",
        "kyaaaaakkkaaaacBk",
        "kyaoookxXxkooocBk",
        "kyaoookxxxkooocBk",
        "kycccccckccccccBk",
        "kBBBBBBBBBBBBBBDk",
        "kkkkkkkkkkkkkkkkk",
    ];
    pub const FOLDED_BALL: [&str; 9] = [
        "....kkkkkkk....",
        "..kkXxkXkxzkk..",
        ".kXxxkxXxkxxzk.",
        "kXxxkxxxxxkxxzk",
        "kkkekkkekkkekkk",
        "kxxxkxxxxxkxxzk",
        ".kxxxkxxxkxzzk.",
        "..kkxzkxkzzkk..",
        "....kkkkkkk....",
    ];
    pub const FOLDED_SCREEN: [&str; 24] = [
        "kkkkkkkkkkkkk", "kYykYykYyyyBk", "kykkykkyTttBk", "kytdytdytdtBk", "kydtydtydtdBk", "kytdytdytdtBk",
        "kydtydtydtdBk", "kytdytdytdtBk", "kydtydtydtdBk", "kytdytdytdtBk", "kydtydtydtdBk", "kytdytdytdtBk",
        "kydtydtydtdBk", "kytdytdytdtBk", "kydtydtydtdBk", "kytdytdytdtBk", "kydtydtydtdBk", "kytdytdytdtBk",
        "kydtydtydtdBk", "kytdytdytdtBk", "kydtydtydtdBk", "kBBkBBkBBBBDk", "kkkkkkkkkkkkk", ".k.........k.",
    ];
    pub const CLOCK_PLATE: [&str; 11] = [
        "kkkkkkkkkkkkkkkkkkk",
        "kYYYyyyyyyyyyyyyyBk",
        "kyddddddddddddddddk",
        "kydeeededdededeedBk",
        "kydededeedddeddddBk",
        "kydededeeddededeedk",
        "kydeeededdededdedBk",
        "kyddddddddddddddddk",
        "kyddddddddddddddddk",
        "kBBBBBBBBBBBBBBBBDk",
        "kkkkkkkkkkkkkkkkkkk",
    ];
    pub const CHAIN_COIL: [&str; 15] = [
        "....kkkkkkkk....",
        "..kkXzkXzkXzkk..",
        ".kXzkkkkkkkkXzk.",
        "kXzkXzkXzkXzkXzk",
        "kzkXkkkkkkkkXkzk",
        "kkXkk......kkXkk",
        "kXkk..kkkk..kkXk",
        "kzkk..kYyk..kkzk",
        "kkXkk.kkyk.kkXkk",
        "kzkXkkkkykkkXkzk",
        "kXzkXzkyykXzkXzk",
        ".kXzkkkkkkkkXzk.",
        "..kkXzkXzkXzkk..",
        "....kkkkkkkk....",
        "................",
    ];
    pub const TETHER_KIT: [&str; 15] = [
        "...kkkkkkk...kk.",
        ".kkXxxxxXxkkkYyk",
        "kXxkkkkkkkxxkyBk",
        "kxkkXxxxXkkxkyBk",
        "kxkXkkkkkxkxkyBk",
        "kxkxk...kxkxkyBk",
        "kxkxk...kxkxkyBk",
        "kxkXkkkkkXkxkyBk",
        "kxkkXxxxxkkxkyBk",
        "kXxkkkkkkkxxkyBk",
        ".kkXxxxxXxkkYkyk",
        "..kekkkkkek.kkk.",
        "..kEek.keEk.....",
        "...kk...kk......",
        "................",
    ];
    pub const VALET_KIT: [&str; 17] = [
        "kkk...........kkk",
        "kEek.........keEk",
        "keEek.......keEek",
        ".keEek.....keEek.",
        "..keEek...keEek..",
        "...keEek.keEek...",
        "....keEekeEek....",
        ".....keEeEek.....",
        "......kcEck......",
        "....kkkkkkkkk....",
        "...kTttttttttk...",
        "...kTtkkkkkttk...",
        "...kttkfffkttkkk.",
        "...kttkfkfkttffk.",
        "...kttkkkkkttkkk.",
        "...kdddddddddk...",
        "...kkkkkkkkkkk...",
    ];
    pub const LANTERN: [&str; 17] = [
        "....kkkkk....",
        "...k.....k...",
        "...kkkkkkk...",
        "..kYyyyyyBk..",
        ".kkkkkkkkkkk.",
        "..kkeeeeekk..",
        "..kyeEEEeBk..",
        "..kyeEwEeBk..",
        "..kyeEwEeBk..",
        "..kyeEwEeBk..",
        "..kyeEEEeBk..",
        "..kkeeeeekk..",
        ".kkkkkkkkkkk.",
        "..kYyyyyyBk..",
        ".kyyyyyyyyBk.",
        ".kBBBBBBBBDk.",
        ".kkkkkkkkkkk.",
    ];
    /// The unlit lantern with the rolled blanket strapped under it.
    pub const LANTERN_KIT: [&str; 22] = [
        "......kkkkk......",
        ".....k.....k.....",
        ".....kkkkkkk.....",
        "....kYyyyyyBk....",
        "...kkkkkkkkkkk...",
        "....kydddddBk....",
        "....kyddtddBk....",
        "....kyddtddBk....",
        "....kyddtddBk....",
        "....kydddddBk....",
        "...kkkkkkkkkkk...",
        "....kYyyyyyBk....",
        "...kkkkkkkkkkk...",
        ".kkcctekcctekckk.",
        "kcckccteccckcctek",
        "kckkkcteccctecctk",
        "kckekcteccctecctk",
        "kckkkcteccctecctk",
        "kcckccteccckcctek",
        ".kkcctekcctekckk.",
        "...kkkkkkkkkkk...",
        ".................",
    ];
    pub const SCREW: [&str; 14] = [
        ".kkkkkkk.", "kSSSSSssk", "kSskkkssk", "kssssssgk", ".kkkkkkk.", "...kSk...", "...ksSk..",
        "..kSsk...", "...ksSk..", "..kSsk...", "...ksSk..", "..kSsk...", "...ksk...", "....k....",
    ];
    pub const SOCK: [&str; 14] = [
        "...kkkkkkk..", "...kwwwwwk..", "...kwwwwwk..", "...keeeeek..", "...ktttttk..", "...keeeeek..", "...ktttttk..",
        "..kttttttk..", ".kttttttdk..", "kTttttttdk..", "kTtttttdk...", "kTTtttdk....", ".kkkkkkk....", "............",
    ];
    pub const COOKIE: [&str; 13] = [
        "....kkkkk....", "..kkaaaaakk..", ".kaaaaaabbak.", ".kabbaaabbak.", "kaabbaaaaaaok", "kaaaaaabbaaok", "kabbaaabbakk.",
        "kabbaaaaak...", "kaaaabbaak...", ".kaaabbaaakk.", ".koaaaaaabok.", "..kkoooookk..", "....kkkkk....",
    ];
    pub const PIXEL: [&str; 11] = [
        "..TTTTTTT..", ".TXXXXXXXT.", "TXwwwwwwwXT", "TXwwwwwwwXT", "TXwwwwwwwXT", "TXwwwwwwwXT",
        "TXwwwwwwwXT", "TXwwwwwwwXT", "TXwwwwwwwXT", ".TXXXXXXXT.", "..TTTTTTT..",
    ];
    pub const DUST: [&str; 12] = [
        "...k......k....", "..ksk....ksk...", "..kssk..kssk...", "..kkSskkSskk...", ".ksSSSSSSSSsk..", "ksSSSSSSSSSSsk.",
        "kSSkwSSSkwSSsk.", "kSSkkSSSkkSSSsk", "ksSSSSkSSSSSSsk", ".ksSSSSSSSSSsk.", "..kksskssksskk.", "....kk.kk.kk...",
    ];
    pub const WRENCH: [&str; 17] = [
        ".kkk.kkk.", "kSskkksgk", "kSsk.ksgk", "kSsskssgk", ".kSssssk.", "..ksssk..", "..kSsgk..", "..kSsgk..", "..kSsgk..",
        "..kSsgk..", "..kSsgk..", "..kSsgk..", ".kSsssgk.", ".kSkkkgk.", ".kSkkkgk.", ".kSsssgk.", "..kkkkk..",
    ];
    pub const ASTROPHAGE: [&str; 14] = [
        ".....eeee.....", "...eekkkkee...", "..ekkkkkkkke..", ".ekkbbkkkkkke.", ".ekbkkkkkkkke.", "ekkbkkkeekkkke", "ekkkkkeEEekkke",
        "ekkkkkeEEekkke", "ekkkkkkeekkbke", ".ekkkkkkkkbke.", ".ekkkkkkbbkke.", "..ekkkkkkkke..", "...eekkkkee...", ".....eeee.....",
    ];
    pub const CURSOR: [&str; 15] = [
        "k.........", "kk........", "kwk.......", "kwwk......", "kwwwk.....", "kwwwwk....", "kwwwwwk...", "kwwwwwwk..",
        "kwwwwwwwk.", "kwwwwkkkkk", "kwwkwwk...", "kwk.kwwk..", "kk..kwwk..", ".....kwwk.", "......kk..",
    ];
    pub const HOOK: [&str; 10] = [
        "...kkk...", "..kYyBk..", "...kkk...", "...kyk...", "...kyk...",
        "kk.kyk...", "kykkyk...", "kyykyk...", ".kyyyk...", "..kkk....",
    ];
    pub const PIN: [&str; 18] = [
        "..kkk..", ".kXxzk.", ".kXxzk.", ".kXxzk.", ".keeek.", "..kxk..", ".keeek.", ".kXxzk.", "kXxxxzk",
        "kXxxxzk", "kXxxxzk", "kXxxxzk", "kXxxxzk", "kXxxxzk", ".kXxzk.", ".kXxzk.", ".kzzzk.", ".kkkkk.",
    ];
    pub const BOLT: [&str; 9] = [
        "..kkkkk..", ".kYYyyBk.", "kYyyyyyBk", "kYykkkyBk", "kyykDkyBk", "kyykkkyBk", "kyyyyyBDk", ".kBBBBDk.", "..kkkkk..",
    ];
    pub const TAPE_CASE: [&str; 11] = [
        "..kkkkkkkk...", ".kTttttttdk..", "kTttkkkkttdk.", "kTtkffffktdk.", "kttkfkkfktdk.", "kttkfkkfktdk.",
        "kttkffffktdk.", "ktttkkkkttdkk", "kdttttttttdfk", "kddddddddddkk", ".kkkkkkkkkk..",
    ];
    /// An eye, crossed out.
    pub const NO_PEEKING: [&str; 13] = [
        "e.............e.",
        ".e...........e..",
        "..e.eeeeeee.e...",
        "...eEEEEEEEe....",
        "..e.e.EEE.e.e...",
        ".e...eEkEe...e..",
        "e.....eEe.....e.",
        ".e...eEEEe...e..",
        "..e.e.EEE.e.e...",
        "...eEEEEEEEe....",
        "..e.eeeeeee.e...",
        ".e...........e..",
        "e.............e.",
    ];
    pub const NOTE_EIGHTH: [&str; 12] = [
        "....kkk..", "....keekk", "....keeek", "....kekek", "....kekkk", "....kek..",
        ".kkkkek..", "keeeeek..", "keEeeek..", "keeeek...", ".kkkk....", ".........",
    ];
    pub const NOTE_BEAM: [&str; 12] = [
        "...kkkkkkkk", "...keeeeeek", "...keeeeeek", "...kekkkkek", "...kek..kek", "...kek..kek",
        ".kkkek.kkek", "keeeekkeeek", "keEeekkEeek", "keeek.keeek", ".kkk...kkk.", "...........",
    ];
    pub const NOTE_HALF: [&str; 12] = [
        "....kkk", "....kek", "....kek", "....kek", "....kek", "....kek",
        ".kkkkek", "keeeeek", "kekkkek", "keeeek.", ".kkkk..", ".......",
    ];
    pub const CHEVRON_LEFT: [&str; 9] = [
        "....kkk..kkk", "...keek.keek", "..keek.keek.", ".keek.keek..", "keek.keek...",
        ".keek.keek..", "..keek.keek.", "...keek.keek", "....kkk..kkk",
    ];
    pub const CHEVRON_RIGHT: [&str; 9] = [
        "kkk..kkk....", "keek.keek...", ".keek.keek..", "..keek.keek.", "...keek.keek",
        "..keek.keek.", ".keek.keek..", "keek.keek...", "kkk..kkk....",
    ];
    pub const CROSS: [&str; 11] = [
        ".kk.....kk.", "keek...keek", "keeek.keeek", ".keeekeeek.", "..keeeeek..", "...keeek...",
        "..keeeeek..", ".keeekeeek.", "keeek.keeek", "keek...keek", ".kk.....kk.",
    ];
    /// Eridian numerals 0..=5 (from the interview board).
    pub const DIGITS: [[&str; 9]; 6] = [
        ["...aa..", "..a..a.", "..a..a.", "..a.a..", "..aa...", ".aa....", "a.a....", "..a..a.", "...aa.."],
        [".aaaaa.", "...a...", "...a...", "...a...", "...a...", "...a...", "...a...", "...a...", ".aaaaa."],
        ["a.....a", "a.....a", ".a...a.", ".a...a.", ".a...a.", "..a.a..", "..a.a..", "...a...", "...a..."],
        ["aa.....", "..a....", "..a....", "...a...", "...a...", "..a.a..", "..a.a..", ".a...a.", "a.....a"],
        [".......", "...a...", "...a...", "...a...", "aaaaaaa", "...a...", "...a...", "...a...", "......."],
        ["a.....a", "a.....a", ".a...a.", "aaaaaaa", ".a...a.", "..a.a..", "..a.a..", "...a...", "...a..."],
    ];
    pub const COLON: [&str; 9] = [".", ".", "a", "a", ".", "a", "a", ".", "."];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn art_maps_are_rectangular_and_in_the_palette() {
        let mut maps: Vec<&[&str]> = vec![
            &art::CAPSULE_LID,
            &art::CAPSULE_BASE,
            &art::LANTERN,
            &art::CURSOR,
            &art::HOOK,
            &art::PIN,
            &art::BOLT,
            &art::TAPE_CASE,
            &art::NO_PEEKING,
            &art::NOTE_EIGHTH,
            &art::NOTE_BEAM,
            &art::NOTE_HALF,
            &art::CHEVRON_LEFT,
            &art::CHEVRON_RIGHT,
            &art::CROSS,
        ];
        maps.extend([
            &art::DOMINO[..],
            &art::DOMINO_BOX,
            &art::BELL,
            &art::CAPSULE,
            &art::CAPSULE_EMPTY,
            &art::BOWLING_KIT,
            &art::FOLDED_BALL,
            &art::FOLDED_SCREEN,
            &art::CLOCK_PLATE,
            &art::CHAIN_COIL,
            &art::TETHER_KIT,
            &art::VALET_KIT,
            &art::LANTERN_KIT,
            &art::SCREW,
            &art::SOCK,
            &art::COOKIE,
            &art::PIXEL,
            &art::DUST,
            &art::WRENCH,
            &art::ASTROPHAGE,
        ]);
        for map in maps {
            for row in map {
                assert_eq!(row.len(), map[0].len(), "{row:?} in {map:?}");
                for ch in row.chars().filter(|&c| c != '.') {
                    assert!(paint(ch).is_some(), "{ch:?} in {map:?}");
                }
            }
        }
    }

    #[test]
    fn a_quarter_turn_lays_a_domino_on_its_face() {
        let up = sprite(&art::DOMINO);
        let (flat, at) = rotated(&up, Vec2::new(6.0, 16.0), FRAC_PI_2);
        let ink = flat.ink_bounds().unwrap();
        assert_eq!((ink.width(), ink.height()), (16, 6));
        // It lies to the right of the corner it fell over, on the floor.
        assert_eq!((ink.left - at.x, ink.bottom - at.y), (0, 0));
    }

    #[test]
    fn the_ball_has_thirty_struts() {
        let (verts, edges) = icosahedron();
        assert_eq!(edges.len(), 30);
        for v in verts {
            let r = v.iter().map(|c| c * c).sum::<f32>().sqrt();
            assert!((r - 1.0).abs() < 1e-4);
        }
    }
}
