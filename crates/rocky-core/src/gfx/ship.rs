//! Rocky's ship *Blip-A*: the app window he lives in, with a minimizable trophy shelf.
//!
//! The shell opens the ship (`Output::ShowShip`), lays it out with [`ShipView::layout`],
//! renders it with [`ShipView::render`] on every model or hover change, and maps clicks
//! with [`ShipView::hit`]. Like the panel, geometry is 1x pixel art scaled by Rocky's
//! integer scale; text is set at full resolution on top.
//!
//! ```text
//! +-[hex] BLIP-A  ·  ROCKY'S SHIP ------------------ [–][×]-+   header (drag to move)
//! | [Lab Partner] [=========-----------]   52/80           |   status strip
//! | Favorites 2/4 |  Best streak 3  |  Focus 1 done         |
//! | TROPHY SHELF                          3/6 unlocked     |
//! |  ( vial )   ( prism )   ( tape )                       |   2 x 3 trophy alcoves
//! | ===================================================== |   (a plank under each row)
//! |  ( ship )   ( badge )   ( chart )                      |
//! | ===================================================== |
//! | [ hovered trophy: name + quote, or ??? + hint ]        |   info box (3 lines)
//! | [Call Rocky] [Focus] [Gift] [Settings] [Minimize]      |   action bar
//! +--------------------------------------------------------+
//! ```
//!
//! Look: obsidian hull `#1E1B18` with Xenonite-teal `#3DA58A` and sandstone-amber
//! `#D48A4C` trim and hex rivets. Unlocked trophies glow teal in their alcove; locked ones
//! are dark silhouettes labelled "???", and hovering one shows how to earn it.

use crate::geom::{IRect, IVec2};
use crate::gfx::raster::{Canvas, Mask, Rgba};
use crate::gfx::text;
use crate::io::{ShipViewModel, TrophyId};
use crate::mind::bond::{TIERS, level_for};

/// The hull's obsidian body `#1E1B18`.
pub const HULL: Rgba = [0x1E, 0x1B, 0x18, 0xFF];
/// Xenonite-teal trim `#3DA58A`.
pub const TEAL: Rgba = [0x3D, 0xA5, 0x8A, 0xFF];
/// Sandstone-amber trim `#D48A4C`.
pub const AMBER: Rgba = [0xD4, 0x8A, 0x4C, 0xFF];
const TEAL_DARK: Rgba = [0x1F, 0x6B, 0x58, 0xFF];
const TEAL_LIGHT: Rgba = [0x8F, 0xE3, 0xC9, 0xFF];
const AMBER_DARK: Rgba = [0x8A, 0x55, 0x30, 0xFF];
const AMBER_LIGHT: Rgba = [0xF0, 0xB0, 0x70, 0xFF];
const PLANK_SHADE: Rgba = [0x4A, 0x2E, 0x1A, 0xFF];
const HEADER_FILL: Rgba = [0x2A, 0x26, 0x22, 0xFF];
const WELL: Rgba = [0x12, 0x10, 0x0E, 0xFF];
const SEAM: Rgba = [0x3A, 0x33, 0x2D, 0xFF];
const ALCOVE_LOCKED: Rgba = [0x2C, 0x27, 0x23, 0xFF];
const ALCOVE_UNLOCKED: Rgba = [0x1F, 0x2E, 0x29, 0xFF];
const ALCOVE_HOVER: Rgba = [0x2A, 0x3F, 0x38, 0xFF];
const GLOW: Rgba = [0x3D, 0xA5, 0x8A, 0x60];
const GLOW_FAINT: Rgba = [0x3D, 0xA5, 0x8A, 0x28];
/// Locked trophies are drawn as this dark silhouette.
pub const SILHOUETTE: Rgba = [0x0E, 0x0C, 0x0B, 0xFF];
const BUTTON_FILL: Rgba = [0x2A, 0x26, 0x22, 0xFF];
const BUTTON_HOVER: Rgba = [0x3A, 0x4A, 0x43, 0xFF];
const CLOSE_HOVER: Rgba = [0x8A, 0x3A, 0x2A, 0xFF];
/// Bright text `#F2E8D8`.
pub const INK: Rgba = [0xF2, 0xE8, 0xD8, 0xFF];
/// Dim text `#A8988A`.
pub const DIM_INK: Rgba = [0xA8, 0x98, 0x8A, 0xFF];
const DARK_INK: Rgba = [0x1E, 0x1B, 0x18, 0xFF];

/// The header's title.
pub const TITLE: &str = "BLIP-A  ·  ROCKY'S SHIP";
/// What a locked alcove is labelled.
pub const LOCKED_NAME: &str = "???";

/// Hull width, 1x.
pub const SHIP_W_1X: i32 = 248;
const PAD: i32 = 6;
const HEADER_H: i32 = 16;
const HEADER_BTN_W: i32 = 11;
const HEADER_BTN_H: i32 = 11;
const HEADER_BTN_GAP: i32 = 3;
const ROW1_TOP: i32 = 21;
const ROW_H: i32 = 11;
const ROW2_TOP: i32 = 35;
const SHELF_LABEL_TOP: i32 = 51;
const ALCOVE_TOP: i32 = 61;
const ALCOVE_W: i32 = 74;
const ALCOVE_H: i32 = 42;
const ALCOVE_GAP_X: i32 = 7;
const PLANK_H: i32 = 3;
const ALCOVE_ROW_STEP: i32 = ALCOVE_H + PLANK_H + 4;
const INFO_TOP: i32 = ALCOVE_TOP + 2 * ALCOVE_ROW_STEP + 2;
const INFO_H: i32 = 30;
const BAR_TOP: i32 = INFO_TOP + INFO_H + 5;
const BUTTON_H: i32 = 14;
const BUTTON_GAP: i32 = 4;
/// Hull height, 1x.
pub const SHIP_H_1X: i32 = BAR_TOP + BUTTON_H + PAD;
const HULL_RADIUS: u32 = 6;
const ICON: i32 = 20;
/// Lines the info box holds.
pub const INFO_LINES: usize = 3;

/// Text sizes, 1x (doubled at 100 % DPI).
pub const TITLE_FONT_1X: f32 = 6.5;
pub const BODY_FONT_1X: f32 = 5.5;
pub const SMALL_FONT_1X: f32 = 5.0;

/// What the cursor is over in the ship window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShipHit {
    /// The header outside its buttons: drag to move the window.
    TitleBar,
    /// `[–]` in the header, or the action bar's "Minimize": tuck the ship away.
    Minimize,
    /// `[×]` in the header: close (the shell treats it like minimize).
    Close,
    Trophy(TrophyId),
    /// "Call Rocky" / "On Ship!".
    CallRocky,
    StartFocus,
    GiveGift,
    OpenSettings,
}

/// The action bar, left to right.
pub const ACTIONS: [ShipHit; 5] = [
    ShipHit::CallRocky,
    ShipHit::StartFocus,
    ShipHit::GiveGift,
    ShipHit::OpenSettings,
    ShipHit::Minimize,
];

/// The label of action-bar button `hit` (Call Rocky reads "On Ship!" while he is aboard).
pub fn action_label(hit: ShipHit, rocky_on_ship: bool) -> &'static str {
    match hit {
        ShipHit::CallRocky if rocky_on_ship => "On Ship!",
        ShipHit::CallRocky => "Call Rocky",
        ShipHit::StartFocus => "Focus",
        ShipHit::GiveGift => "Gift",
        ShipHit::OpenSettings => "Settings",
        ShipHit::Minimize => "Minimize",
        _ => "",
    }
}

/// The info-box line for hovering something other than a trophy.
fn action_info(hit: ShipHit, model: &ShipViewModel) -> &'static str {
    match hit {
        ShipHit::TitleBar => "Drag here to move Blip-A.",
        ShipHit::Minimize => "Tuck Blip-A away. Rocky hops down to the taskbar.",
        ShipHit::Close => "Close Blip-A. Trophies stay safe on the shelf!",
        ShipHit::CallRocky if model.rocky_on_ship => "Rocky is aboard! Click to say hello.",
        ShipHit::CallRocky => "Rocky builds a ladder and climbs aboard.",
        ShipHit::StartFocus => "Start (or stop) a focus sprint together.",
        ShipHit::GiveGift => "Give Rocky a gift. Some are his favorites!",
        ShipHit::OpenSettings => "Open Rocky's settings.",
        ShipHit::Trophy(_) => "",
    }
}

/// A laid-out ship window; re-render it whenever the model or the hover changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShipView {
    scale: u32,
    /// Hull rectangles, 1x.
    header: IRect,
    minimize: IRect,
    close: IRect,
    badge: IRect,
    bar: IRect,
    points: IRect,
    stats: [IRect; 3],
    alcoves: [IRect; 6],
    info: IRect,
    buttons: [IRect; 5],
}

fn px(font_1x: f32, scale: u32) -> f32 {
    font_1x * scale as f32
}

/// Width of `s` at `font_1x`, in 1x units (rounded up).
fn width_1x(s: &str, font_1x: f32, scale: u32) -> i32 {
    let w = text::measure(s, px(font_1x, scale)).0 as i32;
    (w + scale as i32 - 1) / scale as i32
}

impl ShipView {
    /// Lay out the ship for `model` at integer `scale`.
    pub fn layout(model: &ShipViewModel, scale: u32) -> Self {
        let s = scale.max(1);
        let right = SHIP_W_1X - PAD;
        let close = IRect::from_xywh(right - HEADER_BTN_W, 3, HEADER_BTN_W, HEADER_BTN_H);
        debug_assert!(close.bottom < HEADER_H);
        let minimize = close.offset(IVec2::new(-(HEADER_BTN_W + HEADER_BTN_GAP), 0));
        let header = IRect::new(0, 0, SHIP_W_1X, HEADER_H);

        // Row 1: the tier badge, the progress bar, the points.
        let badge_w = (width_1x(&model.bond_title, BODY_FONT_1X, s) + 10).clamp(30, 96);
        let badge = IRect::from_xywh(PAD, ROW1_TOP, badge_w, ROW_H);
        let points_w = 40;
        let points = IRect::new(right - points_w, ROW1_TOP, right, ROW1_TOP + ROW_H);
        let bar = IRect::new(badge.right + 6, ROW1_TOP + 3, points.left - 4, ROW1_TOP + 8);

        let column = |i: i32| PAD + i * (ALCOVE_W + ALCOVE_GAP_X);
        let stats = [0, 1, 2].map(|i| IRect::from_xywh(column(i), ROW2_TOP, ALCOVE_W, ROW_H));
        let mut alcoves = [IRect::default(); 6];
        for (i, a) in alcoves.iter_mut().enumerate() {
            let (col, row) = (i as i32 % 3, i as i32 / 3);
            *a = IRect::from_xywh(
                column(col),
                ALCOVE_TOP + row * ALCOVE_ROW_STEP,
                ALCOVE_W,
                ALCOVE_H,
            );
        }
        let info = IRect::new(PAD, INFO_TOP, right, INFO_TOP + INFO_H);
        let button_w = (SHIP_W_1X - 2 * PAD - 4 * BUTTON_GAP) / 5;
        let buttons = [0, 1, 2, 3, 4].map(|i| {
            IRect::from_xywh(
                PAD + i * (button_w + BUTTON_GAP),
                BAR_TOP,
                button_w,
                BUTTON_H,
            )
        });
        Self {
            scale: s,
            header,
            minimize,
            close,
            badge,
            bar,
            points,
            stats,
            alcoves,
            info,
            buttons,
        }
    }

    /// Canvas size in px.
    pub fn size(&self) -> IVec2 {
        let s = self.scale as i32;
        IVec2::new(SHIP_W_1X * s, SHIP_H_1X * s)
    }

    /// The integer scale this view was laid out at.
    pub fn scale(&self) -> u32 {
        self.scale
    }

    fn scaled(&self, r: IRect) -> IRect {
        let s = self.scale as i32;
        IRect::new(r.left * s, r.top * s, r.right * s, r.bottom * s)
    }

    /// Every clickable target with its canvas-local rectangle, in hit-test order.
    /// `Minimize` appears twice (the header's `[–]` and the action bar's button);
    /// `TitleBar` is the header (its buttons are listed, and hit, first).
    pub fn targets(&self) -> Vec<(ShipHit, IRect)> {
        let mut t = vec![
            (ShipHit::Minimize, self.scaled(self.minimize)),
            (ShipHit::Close, self.scaled(self.close)),
        ];
        for (id, r) in TrophyId::ALL.into_iter().zip(self.alcoves) {
            t.push((ShipHit::Trophy(id), self.scaled(r)));
        }
        for (hit, r) in ACTIONS.into_iter().zip(self.buttons) {
            t.push((hit, self.scaled(r)));
        }
        t.push((ShipHit::TitleBar, self.scaled(self.header)));
        t
    }

    /// Canvas-local rectangle of `hit` (the header's for `Minimize`; the whole header for
    /// `TitleBar`).
    pub fn hit_rect(&self, hit: ShipHit) -> Option<IRect> {
        self.targets()
            .into_iter()
            .find(|&(h, _)| h == hit)
            .map(|(_, r)| r)
    }

    /// Canvas-local rectangle of the info box (hovered trophy or button text).
    pub fn info_rect(&self) -> IRect {
        self.scaled(self.info)
    }

    /// Canvas-local rectangles of the status chips (favorites, streak, focus).
    pub fn stat_rects(&self) -> [IRect; 3] {
        self.stats.map(|r| self.scaled(r))
    }

    /// Canvas-local rectangle of the tier badge.
    pub fn badge_rect(&self) -> IRect {
        self.scaled(self.badge)
    }

    /// Canvas-local rectangle of the bond progress bar.
    pub fn bar_rect(&self) -> IRect {
        self.scaled(self.bar)
    }

    /// What is under canvas-local point `p`.
    pub fn hit(&self, p: IVec2) -> Option<ShipHit> {
        self.targets()
            .into_iter()
            .find(|(_, r)| r.contains(p))
            .map(|(h, _)| h)
    }

    /// The three status-chip texts: `(label, value)`.
    pub fn stat_texts(model: &ShipViewModel) -> [(String, String); 3] {
        let focus = if model.focus_label.is_empty() {
            ("Focus".to_owned(), format!("{} done", model.focus_sessions))
        } else {
            match model.focus_label.split_once(' ') {
                Some((a, b)) => (a.to_owned(), b.to_owned()),
                None => (model.focus_label.clone(), String::new()),
            }
        };
        [
            (
                "Favorites".to_owned(),
                format!("{}/{}", model.favorites_found, model.favorites_total),
            ),
            ("Best streak".to_owned(), model.best_streak.to_string()),
            focus,
        ]
    }

    /// The bond bar's fill fraction (0..=1) and its caption.
    pub fn progress(model: &ShipViewModel) -> (f32, String) {
        let level = level_for(model.bond_points);
        let start = TIERS
            .get(level.saturating_sub(1) as usize)
            .map_or(0, |&(min, _)| min);
        match model.next_tier_points {
            Some(next) if next > start => {
                let done = model.bond_points.saturating_sub(start) as f32;
                let fraction = (done / (next - start) as f32).clamp(0.0, 1.0);
                (fraction, format!("{}/{}", model.bond_points, next))
            }
            _ => (1.0, "MAX!".to_owned()),
        }
    }

    /// The info box's lines for `hover`: the hovered trophy's name and quote (or "???" and
    /// its hint while locked), or what the hovered button does, else a friendly default.
    /// Wrapped to the box and at most [`INFO_LINES`] long (the last line ends in "…"
    /// when the text did not fit). The first entry is the heading (may be empty).
    pub fn info_lines(&self, model: &ShipViewModel, hover: Option<ShipHit>) -> Vec<String> {
        let (heading, body) = match hover {
            Some(ShipHit::Trophy(id)) => match model.trophy(id) {
                Some(t) if t.unlocked => {
                    (t.name.clone(), format!("\u{201C}{}\u{201D}", t.rocky_quote))
                }
                Some(t) => (
                    format!("{LOCKED_NAME}  Locked"),
                    format!("To unlock: {}.", t.unlock_hint),
                ),
                None => (String::new(), String::new()),
            },
            Some(hit) => (String::new(), action_info(hit, model).to_owned()),
            None if model.rocky_on_ship => (
                "Rocky is aboard!".to_owned(),
                "Hover a trophy to see it; click it and Rocky tells you all about it.".to_owned(),
            ),
            None => (
                String::new(),
                "Hover a trophy to see it; click it and Rocky tells you all about it. \
                 Call Rocky to bring him aboard!"
                    .to_owned(),
            ),
        };
        let max_w = self.info_text_width();
        let fpx = px(BODY_FONT_1X, self.scale);
        let mut lines = Vec::new();
        if !heading.is_empty() {
            lines.push(fit_line(&heading, fpx, max_w));
        }
        let wrapped = text::wrap(&body, fpx, max_w);
        let room = INFO_LINES - lines.len();
        let truncated = wrapped.len() > room;
        lines.extend(wrapped.into_iter().take(room));
        if truncated && let Some(last) = lines.last_mut() {
            *last = ellipsize(last, fpx, max_w);
        }
        lines
    }

    /// Usable text width inside the info box, px.
    pub fn info_text_width(&self) -> u32 {
        ((self.info.width() - 8) * self.scale as i32) as u32
    }

    /// Draw the ship into `dst` (reset to [`ShipView::size`]), highlighting `hover`.
    pub fn render(&self, model: &ShipViewModel, hover: Option<ShipHit>, dst: &mut Canvas) {
        let s = self.scale;
        let si = s as i32;
        let mut small = Canvas::new(SHIP_W_1X as u32, SHIP_H_1X as u32);
        self.draw_hull_1x(&mut small);
        self.draw_header_1x(&mut small, hover);
        self.draw_status_1x(&mut small, model);
        self.draw_shelf_1x(&mut small, model, hover);
        rounded_well(&mut small, self.info, WELL, SEAM);
        for (i, (hit, r)) in ACTIONS.into_iter().zip(self.buttons).enumerate() {
            let primary = i == 0;
            let fill = match (hover == Some(hit), primary, model.rocky_on_ship) {
                (true, _, _) => BUTTON_HOVER,
                (false, true, false) => AMBER,
                (false, true, true) => TEAL_DARK,
                _ => BUTTON_FILL,
            };
            let border = if hover == Some(hit) { TEAL_LIGHT } else { TEAL };
            small.rounded_rect(r, 3, fill, Some(border));
        }

        dst.reset(small.w * s, small.h * s);
        dst.blit_scaled(&small, IVec2::ZERO, s);

        // Text, at full resolution.
        let tpx = px(TITLE_FONT_1X, s);
        let bpx = px(BODY_FONT_1X, s);
        let spx = px(SMALL_FONT_1X, s);
        let centred_y =
            |r: IRect, fpx: f32| r.top * si + (r.height() * si - text::line_height(fpx) as i32) / 2;
        text::draw_text(
            dst,
            TITLE,
            (PAD + 11) * si,
            centred_y(self.header, tpx),
            tpx,
            AMBER,
        );

        let badge = self.scaled(self.badge);
        text::draw_text_centered(
            dst,
            &fit_line(&model.bond_title, bpx, (badge.width() - 4 * si) as u32),
            badge.left,
            badge.width(),
            centred_y(self.badge, bpx),
            bpx,
            INK,
        );
        let (_, caption) = Self::progress(model);
        let points = self.scaled(self.points);
        let cw = text::measure(&caption, bpx).0 as i32;
        text::draw_text(
            dst,
            &caption,
            points.right - cw,
            centred_y(self.points, bpx),
            bpx,
            AMBER_LIGHT,
        );

        for ((label, value), r) in Self::stat_texts(model).iter().zip(self.stats) {
            let rr = self.scaled(r);
            let gap = 3 * si;
            let lw = text::measure(label, bpx).0 as i32;
            let vw = text::measure(value, bpx).0 as i32;
            let x = rr.left + (rr.width() - lw - gap - vw) / 2;
            let y = centred_y(r, bpx);
            text::draw_text(dst, label, x, y, bpx, DIM_INK);
            text::draw_text(dst, value, x + lw + gap, y, bpx, AMBER_LIGHT);
        }

        let label_y = SHELF_LABEL_TOP * si;
        text::draw_text(dst, "TROPHY SHELF", PAD * si, label_y, spx, AMBER);
        let count = format!(
            "{}/{} unlocked",
            model.unlocked_count(),
            TrophyId::ALL.len()
        );
        let cw = text::measure(&count, spx).0 as i32;
        text::draw_text(
            dst,
            &count,
            (SHIP_W_1X - PAD) * si - cw,
            label_y,
            spx,
            DIM_INK,
        );

        for (r, id) in self.alcoves.iter().zip(TrophyId::ALL) {
            let info = model.trophy(id);
            let unlocked = info.is_some_and(|t| t.unlocked);
            let name = match info {
                Some(t) if unlocked => t.name.as_str(),
                _ => LOCKED_NAME,
            };
            let rr = self.scaled(*r);
            let name = fit_line(name, spx, (rr.width() - 4 * si) as u32);
            let ink = if unlocked { INK } else { DIM_INK };
            text::draw_text_centered(dst, &name, rr.left, rr.width(), (r.top + 28) * si, spx, ink);
        }

        let lh = text::line_height(bpx) as i32;
        let info = self.scaled(self.info);
        let lines = self.info_lines(model, hover);
        let block = lines.len() as i32 * lh;
        let mut y = info.top + (info.height() - block) / 2;
        let has_heading =
            matches!(hover, Some(ShipHit::Trophy(_))) || (hover.is_none() && model.rocky_on_ship);
        for (i, line) in lines.iter().enumerate() {
            let ink = match (i, has_heading, hover) {
                (0, true, Some(ShipHit::Trophy(id)))
                    if model.trophy(id).is_some_and(|t| t.unlocked) =>
                {
                    AMBER_LIGHT
                }
                (0, true, Some(ShipHit::Trophy(_))) => DIM_INK,
                (0, true, None) => TEAL_LIGHT,
                _ => INK,
            };
            text::draw_text(dst, line, info.left + 4 * si, y, bpx, ink);
            y += lh;
        }

        for (hit, r) in ACTIONS.into_iter().zip(self.buttons) {
            let ink = match (hit, model.rocky_on_ship, hover == Some(hit)) {
                (ShipHit::CallRocky, false, false) => DARK_INK,
                _ => INK,
            };
            let label = action_label(hit, model.rocky_on_ship);
            text::draw_text_centered(
                dst,
                label,
                r.left * si,
                r.width() * si,
                centred_y(r, bpx),
                bpx,
                ink,
            );
        }
    }

    fn draw_hull_1x(&self, c: &mut Canvas) {
        let mut hull = Mask::new(c.w, c.h);
        hull.fill_rounded_rect(IRect::new(0, 0, SHIP_W_1X, SHIP_H_1X), HULL_RADIUS);
        let edge = hull.outline();
        let mut inner = hull.clone();
        inner.subtract(&edge);
        let ring2 = inner.outline();
        inner.paint(c, IVec2::ZERO, HULL);
        edge.paint(c, IVec2::ZERO, TEAL);
        ring2.paint(c, IVec2::ZERO, TEAL_DARK);
        // Rivets in the corners and halfway down each side.
        let mid = SHIP_H_1X / 2 - 2;
        for (x, y) in [
            (2, HEADER_H + 3),
            (SHIP_W_1X - 6, HEADER_H + 3),
            (1, mid),
            (SHIP_W_1X - 5, mid),
            (2, SHIP_H_1X - 7),
            (SHIP_W_1X - 6, SHIP_H_1X - 7),
        ] {
            rivet(c, IVec2::new(x, y));
        }
    }

    fn draw_header_1x(&self, c: &mut Canvas, hover: Option<ShipHit>) {
        let band = IRect::new(2, 2, SHIP_W_1X - 2, HEADER_H);
        let mut m = Mask::new(c.w, c.h);
        m.fill_rounded_rect(band, HULL_RADIUS - 2);
        m.fill_rect(IRect::new(band.left, band.top + 4, band.right, band.bottom));
        m.paint(c, IVec2::ZERO, HEADER_FILL);
        c.fill_rect(IRect::new(2, HEADER_H, SHIP_W_1X - 2, HEADER_H + 1), AMBER);
        c.fill_rect(
            IRect::new(2, HEADER_H + 1, SHIP_W_1X - 2, HEADER_H + 2),
            AMBER_DARK,
        );
        hex(c, IVec2::new(PAD, 4), TEAL, TEAL_LIGHT);
        for (hit, r) in [
            (ShipHit::Minimize, self.minimize),
            (ShipHit::Close, self.close),
        ] {
            let hot = hover == Some(hit);
            let fill = match (hot, hit) {
                (true, ShipHit::Close) => CLOSE_HOVER,
                (true, _) => BUTTON_HOVER,
                _ => WELL,
            };
            c.rounded_rect(r, 2, fill, Some(if hot { TEAL_LIGHT } else { TEAL_DARK }));
            let ink = if hot { INK } else { TEAL_LIGHT };
            // "[" and "]" around a 3 x 3 glyph centred on (cx, cy), one pixel clear of them.
            let (l, rt, t, b) = (r.left + 2, r.right - 3, r.top + 2, r.bottom - 2);
            for x in [l, rt] {
                c.fill_rect(IRect::new(x, t, x + 1, b), ink);
            }
            c.fill_rect(IRect::new(l, t, l + 2, t + 1), ink);
            c.fill_rect(IRect::new(l, b - 1, l + 2, b), ink);
            c.fill_rect(IRect::new(rt - 1, t, rt + 1, t + 1), ink);
            c.fill_rect(IRect::new(rt - 1, b - 1, rt + 1, b), ink);
            let cx = (r.left + r.right) / 2;
            let cy = (t + b - 1) / 2;
            if hit == ShipHit::Minimize {
                c.fill_rect(IRect::new(cx - 1, cy, cx + 2, cy + 1), ink);
            } else {
                c.draw_line(IVec2::new(cx - 1, cy - 1), IVec2::new(cx + 1, cy + 1), ink);
                c.draw_line(IVec2::new(cx + 1, cy - 1), IVec2::new(cx - 1, cy + 1), ink);
            }
        }
    }

    fn draw_status_1x(&self, c: &mut Canvas, model: &ShipViewModel) {
        c.rounded_rect(self.badge, 3, TEAL_DARK, Some(TEAL));
        // The bar: a dark well with an amber fill and a lighter top line.
        c.fill_rect(self.bar, SEAM);
        let inner = self.bar.inflate(-1, -1);
        c.fill_rect(inner, WELL);
        let (fraction, _) = Self::progress(model);
        let fill_w = (inner.width() as f32 * fraction).round() as i32;
        if fill_w > 0 {
            let f = IRect::from_xywh(inner.left, inner.top, fill_w, inner.height());
            c.fill_rect(f, AMBER);
            c.fill_rect(IRect::from_xywh(f.left, f.top, f.width(), 1), AMBER_LIGHT);
        }
        for r in self.stats {
            rounded_well(c, r, WELL, SEAM);
        }
    }

    fn draw_shelf_1x(&self, c: &mut Canvas, model: &ShipViewModel, hover: Option<ShipHit>) {
        for (i, (r, id)) in self.alcoves.iter().zip(TrophyId::ALL).enumerate() {
            let unlocked = model.trophy(id).is_some_and(|t| t.unlocked);
            let hot = hover == Some(ShipHit::Trophy(id));
            let fill = match (hot, unlocked) {
                (true, _) => ALCOVE_HOVER,
                (false, true) => ALCOVE_UNLOCKED,
                (false, false) => ALCOVE_LOCKED,
            };
            let border = match (hot, unlocked) {
                (true, _) => TEAL_LIGHT,
                (false, true) => TEAL,
                (false, false) => SEAM,
            };
            // An arched niche: rounder at the top than at the bottom.
            let mut niche = Mask::new(c.w, c.h);
            niche.fill_rounded_rect(*r, 8);
            niche.fill_rect(IRect::new(r.left, r.top + 8, r.right, r.bottom));
            let edge = niche.outline();
            niche.subtract(&edge);
            niche.paint(c, IVec2::ZERO, fill);
            edge.paint(c, IVec2::ZERO, border);
            // Inner shadow under the arch.
            c.fill_rect(
                IRect::new(r.left + 3, r.top + 1, r.right - 3, r.top + 2),
                WELL,
            );
            let at = IVec2::new(r.left + (r.width() - ICON) / 2, r.top + 5);
            draw_icon(c, id, at, unlocked);
            if i % 3 == 0 {
                plank(
                    c,
                    IRect::new(PAD - 2, r.bottom, SHIP_W_1X - PAD + 2, r.bottom + PLANK_H),
                );
            }
        }
    }
}

/// `s`, shortened with "…" until it fits `max_w` px.
fn ellipsize(s: &str, fpx: f32, max_w: u32) -> String {
    let mut chars: Vec<char> = s.chars().collect();
    loop {
        let candidate: String = chars.iter().collect::<String>() + "…";
        if chars.is_empty() || text::measure(&candidate, fpx).0 <= max_w {
            return candidate;
        }
        chars.pop();
        while chars.last() == Some(&' ') {
            chars.pop();
        }
    }
}

/// `s` if it fits `max_w` px, else ellipsized.
fn fit_line(s: &str, fpx: f32, max_w: u32) -> String {
    if text::measure(s, fpx).0 <= max_w {
        s.to_owned()
    } else {
        ellipsize(s, fpx, max_w)
    }
}

fn rounded_well(c: &mut Canvas, r: IRect, fill: Rgba, border: Rgba) {
    c.rounded_rect(r, 3, fill, Some(border));
}

/// A shelf plank: amber top edge, wood, a dark underside, and two brackets.
fn plank(c: &mut Canvas, r: IRect) {
    c.fill_rect(IRect::new(r.left, r.top, r.right, r.top + 1), AMBER_LIGHT);
    c.fill_rect(
        IRect::new(r.left, r.top + 1, r.right, r.bottom - 1),
        AMBER_DARK,
    );
    c.fill_rect(
        IRect::new(r.left, r.bottom - 1, r.right, r.bottom),
        PLANK_SHADE,
    );
    for x in [r.left + 10, r.right - 12] {
        c.fill_rect(IRect::new(x, r.bottom, x + 2, r.bottom + 2), PLANK_SHADE);
    }
}

/// A 4 x 4 hex rivet with a lit top-left and a shaded bottom-right.
fn rivet(c: &mut Canvas, at: IVec2) {
    const PIX: [&[u8; 4]; 4] = [b".hb.", b"hbbs", b"bbss", b".ss."];
    for (y, row) in PIX.iter().enumerate() {
        for (x, &p) in row.iter().enumerate() {
            let rgba = match p {
                b'h' => AMBER_LIGHT,
                b'b' => AMBER,
                b's' => AMBER_DARK,
                _ => continue,
            };
            c.fill_rect(
                IRect::from_xywh(at.x + x as i32, at.y + y as i32, 1, 1),
                rgba,
            );
        }
    }
}

/// The 7 x 8 Xenonite hex emblem in the header.
fn hex(c: &mut Canvas, at: IVec2, fill: Rgba, light: Rgba) {
    const PIX: [&[u8; 7]; 8] = [
        b"..lll..", b".lffff.", b"lfffffd", b"lfffffd", b"lfffffd", b"lfffffd", b".fffdd.",
        b"..ddd..",
    ];
    for (y, row) in PIX.iter().enumerate() {
        for (x, &p) in row.iter().enumerate() {
            let rgba = match p {
                b'l' => light,
                b'f' => fill,
                b'd' => TEAL_DARK,
                _ => continue,
            };
            c.fill_rect(
                IRect::from_xywh(at.x + x as i32, at.y + y as i32, 1, 1),
                rgba,
            );
        }
    }
}

/// A 20 x 20 trophy icon: one byte per pixel, `.` transparent (see [`icon_color`]).
type Icon = [&'static [u8; 20]; 20];

/// The palette of the icon grids.
fn icon_color(p: u8) -> Option<Rgba> {
    Some(match p {
        b'k' => [0x0E, 0x0C, 0x0B, 0xFF],
        b'w' => [0xF4, 0xEF, 0xE6, 0xFF],
        b'g' => [0x9A, 0xA3, 0xA8, 0xFF],
        b'G' => [0x5D, 0x66, 0x6B, 0xFF],
        b'c' => [0xCF, 0xE9, 0xF2, 0xFF],
        b't' => TEAL,
        b'T' => TEAL_DARK,
        b'l' => TEAL_LIGHT,
        b'a' => AMBER,
        b'A' => AMBER_DARK,
        b'y' => [0xFF, 0xD6, 0x5C, 0xFF],
        b'Y' => [0xC9, 0x9A, 0x2E, 0xFF],
        b'r' => [0xE0, 0x53, 0x3D, 0xFF],
        b'n' => [0x22, 0x30, 0x5A, 0xFF],
        b'N' => [0x14, 0x1B, 0x36, 0xFF],
        b'b' => [0x2B, 0x24, 0x20, 0xFF],
        b's' => [0xE8, 0xC9, 0xA0, 0xFF],
        b'S' => [0xB8, 0x92, 0x5E, 0xFF],
        _ => return None,
    })
}

/// The pixel grid of trophy `id`.
pub fn icon(id: TrophyId) -> &'static Icon {
    match id {
        TrophyId::AstrophageVial => &ICON_VIAL,
        TrophyId::XenonitePrism => &ICON_PRISM,
        TrophyId::TapeMeasure => &ICON_TAPE,
        TrophyId::HailMaryModel => &ICON_SHIP,
        TrophyId::FriendshipBadge => &ICON_BADGE,
        TrophyId::EridianStarChart => &ICON_CHART,
    }
}

/// Draw trophy `id` at 1x with its top-left at `at`: in colour with a soft teal glow when
/// `unlocked`, else as a flat dark silhouette.
fn draw_icon(c: &mut Canvas, id: TrophyId, at: IVec2, unlocked: bool) {
    let grid = icon(id);
    let mut shape = Mask::new(ICON as u32 + 4, ICON as u32 + 4);
    for (y, row) in grid.iter().enumerate() {
        for (x, &p) in row.iter().enumerate() {
            if p != b'.' {
                shape.set(x as i32 + 2, y as i32 + 2, true);
            }
        }
    }
    let origin = at - IVec2::new(2, 2);
    if unlocked {
        let ring1 = shape.dilate();
        let mut ring2 = ring1.dilate();
        ring2.subtract(&ring1);
        let mut ring1 = ring1;
        ring1.subtract(&shape);
        ring2.paint(c, origin, GLOW_FAINT);
        ring1.paint(c, origin, GLOW);
        for (y, row) in grid.iter().enumerate() {
            for (x, &p) in row.iter().enumerate() {
                if let Some(rgba) = icon_color(p) {
                    c.fill_rect(
                        IRect::from_xywh(at.x + x as i32, at.y + y as i32, 1, 1),
                        rgba,
                    );
                }
            }
        }
    } else {
        shape.paint(c, origin, SILHOUETTE);
    }
}

const ICON_VIAL: Icon = [
    b"....................",
    b".......kkkkkk.......",
    b".......kaaaAk.......",
    b".......kaaaAk.......",
    b".....kkkkkkkkkk.....",
    b".....kwccccccgk.....",
    b".....kwccccccgk.....",
    b".....kwbbbbbbgk.....",
    b".....kwbrbbrbgk.....",
    b".....kwbbbbbbgk.....",
    b".....kwbbrbbbgk.....",
    b".....kwrbbbbrgk.....",
    b".....kwbbbrbbgk.....",
    b".....kwbrbbbbgk.....",
    b".....kwbbbbrbgk.....",
    b".....kwbbbbbbgk.....",
    b"......kbbbbbbk......",
    b".......kkkkkk.......",
    b"....................",
    b"....................",
];

const ICON_PRISM: Icon = [
    b"....................",
    b".........kk.........",
    b"........kllk........",
    b".......kwltTk.......",
    b"......kwlltTTk......",
    b".....kwllttTTTk.....",
    b"....kwllltttTTTk....",
    b"....kwllltttTTTk....",
    b"....kwllltttTTTk....",
    b"....kwllltttTTTk....",
    b"....kwllltttTTTk....",
    b"....kwllltttTTTk....",
    b"....kwllltttTTTk....",
    b"....kwllltttTTTk....",
    b"....klllltttTTTk....",
    b".....klllttTTTk.....",
    b"......kllttTTk......",
    b".......kkkkkk.......",
    b"....................",
    b"....................",
];

const ICON_TAPE: Icon = [
    b"....................",
    b"....................",
    b"....................",
    b"....kkkkkkkkkk......",
    b"...kyyyyyyyyyyk.....",
    b"..kyyyyyyyyyyyyk....",
    b"..kyyyyYYYYyyyyk....",
    b"..kyyyYkkkkYyyyk....",
    b"..kyyyYkGGkYyyyk....",
    b"..kyyyYkGGkYyyyk....",
    b"..kyyyYkkkkYyyyk....",
    b"..kyyyyYYYYyyyyk....",
    b"..kyyyyyyyyyyyykkkkk",
    b"..kYyyyyyyyyyyssksks",
    b"..kYYyyyyyyyyykkkkkk",
    b"..kYYYyyyyyyyyyk....",
    b"...kYYYyyyyyyyk.....",
    b"....kkkkkkkkkk......",
    b"....................",
    b"....................",
];

const ICON_SHIP: Icon = [
    b".........kk.........",
    b"........kwGk........",
    b"........kwGk........",
    b".......kwggGk.......",
    b".......kwtTGk.......",
    b".......kwggGk.......",
    b"..kk...kwggGk...kk..",
    b".ktTk..kwggGk..ktTk.",
    b".ktTkkkkwggGkkkktTk.",
    b".ktTk..kwggGk..ktTk.",
    b"..kk...kwggGk...kk..",
    b".......kwggGk.......",
    b".......kwtTGk.......",
    b".......kwggGk.......",
    b".......kwggGk.......",
    b"......kGGGGGGk......",
    b".....kGGGGGGGGk.....",
    b".......rayyar.......",
    b"........raar........",
    b".........rr.........",
];

const ICON_BADGE: Icon = [
    b"......kkkkkkkk......",
    b"......kttTTttk......",
    b"......kttTTttk......",
    b"......kttTTttk......",
    b"......kttTTttk......",
    b".......kaaaak.......",
    b".......kkkkkk.......",
    b".....kkyyyyyykk.....",
    b"....kywwyyyyyyyk....",
    b"...kyywyyyyyyyyYk...",
    b"...kywyyyYyyyyyYk...",
    b"...kyyyYYYYYyyyYk...",
    b"...kyyyyYYYyyyyYk...",
    b"...kyyyyYyYyyyyYk...",
    b"...kyyyyyyyyyyYYk...",
    b"....kYyyyyyyyYYk....",
    b".....kkYYYYYYkk.....",
    b".......kkkkkk.......",
    b"....................",
    b"....................",
];

const ICON_CHART: Icon = [
    b"....................",
    b"..kkkkkkkkkkkkkkkk..",
    b"..kssssssssssssssk..",
    b"..kSSSSSSSSSSSSSSk..",
    b"...kNcnnnnnnnnnnk...",
    b"...kNnnnnnnnnnnnk...",
    b"...kNnynnnnnnynnk...",
    b"...kNnntnnnttnnnk...",
    b"...kNnnntytnnnnnk...",
    b"...kNnnnywynnnnnk...",
    b"...kNnnntytnnncnk...",
    b"...kNnntnntnnnnnk...",
    b"...kNnntnnntnnnnk...",
    b"...kNnynnnnynnnnk...",
    b"...kNnnncnnnnnnnk...",
    b"...kNnnnnnnnnnnnk...",
    b"..kkkkkkkkkkkkkkkk..",
    b"..kssssssssssssssk..",
    b"..kSSSSSSSSSSSSSSk..",
    b"..kkkkkkkkkkkkkkkk..",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mind::bond;

    fn model(unlocked: &[TrophyId], on_ship: bool) -> ShipViewModel {
        ShipViewModel {
            bond_title: "Lab Partner".to_owned(),
            bond_points: 52,
            next_tier_points: Some(80),
            favorites_found: 2,
            favorites_total: 4,
            best_streak: 3,
            focus_sessions: 1,
            focus_label: String::new(),
            trophies: bond::trophy_shelf(unlocked),
            rocky_on_ship: on_ship,
        }
    }

    #[test]
    fn icons_are_twenty_by_twenty_in_the_palette() {
        for id in TrophyId::ALL {
            let grid = icon(id);
            let mut ink = 0;
            for row in grid.iter() {
                for &p in row.iter() {
                    assert!(
                        p == b'.' || icon_color(p).is_some(),
                        "{id:?}: {}",
                        p as char
                    );
                    ink += usize::from(p != b'.');
                }
            }
            assert!(ink > 80, "{id:?} has a real shape");
        }
    }

    #[test]
    fn size_scales_with_the_integer_scale() {
        let m = model(&[], false);
        for s in 1..=4 {
            let v = ShipView::layout(&m, s);
            assert_eq!(
                v.size(),
                IVec2::new(SHIP_W_1X * s as i32, SHIP_H_1X * s as i32)
            );
            let mut c = Canvas::default();
            v.render(&m, None, &mut c);
            assert_eq!(c.size(), v.size());
        }
    }

    #[test]
    fn targets_never_overlap_and_lie_inside_the_hull() {
        for s in 1..=3 {
            let v = ShipView::layout(&model(&[], false), s);
            let canvas = IRect::from_pos_size(IVec2::ZERO, v.size());
            let targets: Vec<_> = v
                .targets()
                .into_iter()
                .filter(|(h, _)| *h != ShipHit::TitleBar)
                .collect();
            assert_eq!(targets.len(), 2 + 6 + 5);
            for (i, (a, ra)) in targets.iter().enumerate() {
                assert!(ra.intersection(&canvas) == Some(*ra), "{a:?} inside");
                for (b, rb) in &targets[i + 1..] {
                    assert!(ra.intersection(rb).is_none(), "{a:?} overlaps {b:?}");
                }
            }
        }
    }

    #[test]
    fn every_target_is_hit_at_its_centre() {
        let v = ShipView::layout(&model(&[], false), 2);
        for (hit, r) in v.targets() {
            let centre = IVec2::new((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            let got = v.hit(centre);
            if hit == ShipHit::TitleBar {
                assert_eq!(got, Some(ShipHit::TitleBar), "title centre is not a button");
            } else {
                assert_eq!(got, Some(hit));
            }
        }
        for id in TrophyId::ALL {
            assert!(v.hit_rect(ShipHit::Trophy(id)).is_some());
        }
        assert_eq!(v.hit(IVec2::new(-1, -1)), None);
        assert_eq!(v.hit(v.size()), None);
        // The status strip and the info box are not buttons.
        let info = v.info_rect();
        assert_eq!(v.hit(IVec2::new(info.left + 4, info.top + 4)), None);
        let bar = v.bar_rect();
        assert_eq!(v.hit(IVec2::new(bar.left + 1, bar.top + 1)), None);
    }

    #[test]
    fn the_header_minimize_comes_before_the_action_bar_one() {
        let v = ShipView::layout(&model(&[], false), 2);
        let header = v.hit_rect(ShipHit::Minimize).unwrap();
        assert!(header.bottom <= HEADER_H * 2);
        let both: Vec<_> = v
            .targets()
            .into_iter()
            .filter(|(h, _)| *h == ShipHit::Minimize)
            .collect();
        assert_eq!(both.len(), 2);
        let bar = both[1].1;
        assert_eq!(
            v.hit(IVec2::new(bar.left + 2, bar.top + 2)),
            Some(ShipHit::Minimize)
        );
    }

    #[test]
    fn every_label_fits_its_box() {
        for s in 1..=3u32 {
            let si = s as i32;
            for title in [
                "Strange Alien",
                "Question Friend",
                "Lab Partner",
                "Best Human",
                "Fist My Bump!",
            ] {
                let m = ShipViewModel {
                    bond_title: title.to_owned(),
                    best_streak: 120,
                    favorites_found: 4,
                    focus_sessions: 999,
                    ..model(&TrophyId::ALL, true)
                };
                let v = ShipView::layout(&m, s);
                let badge = v.badge_rect();
                let bpx = px(BODY_FONT_1X, s);
                let spx = px(SMALL_FONT_1X, s);
                assert!(
                    text::measure(title, bpx).0 as i32 <= badge.width() - 4 * si,
                    "{title} @{s}"
                );
                assert!(v.bar_rect().width() >= 30 * si, "the bar keeps some length");
                for ((label, value), r) in ShipView::stat_texts(&m).iter().zip(v.stat_rects()) {
                    let w = text::measure(label, bpx).0 + text::measure(value, bpx).0 + 3 * s;
                    assert!(w as i32 <= r.width() - 2 * si, "{label} {value} @{s}");
                }
                for t in &m.trophies {
                    let r = v.hit_rect(ShipHit::Trophy(t.id)).unwrap();
                    assert!(
                        text::measure(&t.name, spx).0 as i32 <= r.width() - 4 * si,
                        "{} @{s}",
                        t.name
                    );
                }
                for on_ship in [false, true] {
                    for hit in ACTIONS {
                        let r = v.hit_rect(hit).unwrap();
                        let r = if hit == ShipHit::Minimize {
                            v.targets()
                                .into_iter()
                                .filter(|(h, _)| *h == hit)
                                .nth(1)
                                .unwrap()
                                .1
                        } else {
                            r
                        };
                        let w = text::measure(action_label(hit, on_ship), bpx).0 as i32;
                        assert!(w <= r.width() - 4 * si, "{hit:?} @{s}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_running_focus_session_shows_its_countdown() {
        let m = ShipViewModel {
            focus_label: "Focus 18:42".to_owned(),
            ..model(&[], false)
        };
        let [_, _, focus] = ShipView::stat_texts(&m);
        assert_eq!(focus, ("Focus".to_owned(), "18:42".to_owned()));
        let [fav, streak, idle] = ShipView::stat_texts(&model(&[], false));
        assert_eq!(fav.1, "2/4");
        assert_eq!(streak.1, "3");
        assert_eq!(idle.1, "1 done");
    }

    #[test]
    fn the_bar_runs_from_this_tier_to_the_next() {
        let (f, caption) = ShipView::progress(&model(&[], false));
        // Lab Partner starts at 40; the next tier at 80: 12 of 40 points.
        assert!((f - 0.3).abs() < 1e-6, "{f}");
        assert_eq!(caption, "52/80");
        let top = ShipViewModel {
            bond_points: 500,
            next_tier_points: None,
            ..model(&[], false)
        };
        assert_eq!(ShipView::progress(&top), (1.0, "MAX!".to_owned()));
        let fresh = ShipViewModel {
            bond_points: 0,
            next_tier_points: Some(15),
            ..model(&[], false)
        };
        assert_eq!(ShipView::progress(&fresh).0, 0.0);
    }

    #[test]
    fn info_shows_the_quote_or_the_hint_and_always_fits() {
        for s in 1..=3 {
            let m = model(&[TrophyId::TapeMeasure], false);
            let v = ShipView::layout(&m, s);
            let bpx = px(BODY_FONT_1X, s);
            let tape = v.info_lines(&m, Some(ShipHit::Trophy(TrophyId::TapeMeasure)));
            assert_eq!(tape[0], "Tape Measure");
            assert!(tape[1].starts_with('\u{201C}'), "{tape:?}");
            let prism = v.info_lines(&m, Some(ShipHit::Trophy(TrophyId::XenonitePrism)));
            assert!(prism[0].starts_with(LOCKED_NAME));
            assert!(
                prism[1..].join(" ").contains("Question Friend"),
                "{prism:?}"
            );
            let mut hovers: Vec<Option<ShipHit>> = vec![None];
            hovers.extend(v.targets().into_iter().map(|(h, _)| Some(h)));
            for on_ship in [false, true] {
                for unlocked in [&[][..], &TrophyId::ALL[..]] {
                    let m = model(unlocked, on_ship);
                    for &hover in &hovers {
                        let lines = v.info_lines(&m, hover);
                        assert!(!lines.is_empty() && lines.len() <= INFO_LINES, "{hover:?}");
                        let lh = text::line_height(bpx) as i32;
                        assert!(lines.len() as i32 * lh <= v.info_rect().height(), "@{s}");
                        for l in &lines {
                            assert!(text::measure(l, bpx).0 <= v.info_text_width(), "{l} @{s}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn long_text_is_ellipsized_not_clipped() {
        let fpx = 11.0;
        let long = "Rocky measure everything twice and then measure it again just to be sure";
        let fitted = fit_line(long, fpx, 80);
        assert!(fitted.ends_with('…'));
        assert!(text::measure(&fitted, fpx).0 <= 80);
        assert_eq!(fit_line("Gift", fpx, 80), "Gift");
    }

    fn pixel_at(c: &Canvas, r: IRect, dx: i32, dy: i32) -> [u8; 4] {
        c.pixel(r.left + dx, r.top + dy)
    }

    #[test]
    fn the_hull_is_opaque_with_click_through_rounded_corners() {
        let m = model(&[], false);
        let v = ShipView::layout(&m, 2);
        let mut c = Canvas::default();
        v.render(&m, None, &mut c);
        assert_eq!(c.alpha(0, 0), 0, "rounded corner");
        let sz = v.size();
        assert_eq!(c.alpha(sz.x - 1, sz.y - 1), 0);
        assert_eq!(c.alpha(sz.x / 2, sz.y / 2), 255);
        assert_eq!(c.alpha(sz.x / 2, 0), 255, "the teal edge");
    }

    #[test]
    fn locked_alcoves_are_dark_silhouettes_and_unlocked_ones_glow() {
        let v = ShipView::layout(&model(&[], false), 1);
        let mut locked = Canvas::default();
        v.render(&model(&[], false), None, &mut locked);
        let mut open = Canvas::default();
        v.render(&model(&TrophyId::ALL, false), None, &mut open);
        for id in TrophyId::ALL {
            let r = v.hit_rect(ShipHit::Trophy(id)).unwrap();
            let icon_r = IRect::from_xywh(r.left + (r.width() - ICON) / 2, r.top + 5, ICON, ICON);
            let mut bright_locked = 0;
            let mut bright_open = 0;
            for y in 0..ICON {
                for x in 0..ICON {
                    let lum = |p: [u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
                    bright_locked += usize::from(lum(pixel_at(&locked, icon_r, x, y)) > 300);
                    bright_open += usize::from(lum(pixel_at(&open, icon_r, x, y)) > 300);
                }
            }
            assert_eq!(bright_locked, 0, "{id:?} locked shows no colour");
            assert!(bright_open > 10, "{id:?} unlocked is in colour");
        }
    }

    #[test]
    fn hovering_changes_the_picture() {
        let m = model(&[TrophyId::XenonitePrism], true);
        let v = ShipView::layout(&m, 2);
        let mut plain = Canvas::default();
        v.render(&m, None, &mut plain);
        for (hit, _) in v.targets() {
            if hit == ShipHit::TitleBar {
                continue;
            }
            let mut hot = Canvas::default();
            v.render(&m, Some(hit), &mut hot);
            assert_ne!(hot, plain, "{hit:?}");
        }
    }

    #[test]
    fn rendering_is_deterministic() {
        let m = model(
            &[TrophyId::AstrophageVial, TrophyId::EridianStarChart],
            false,
        );
        let v = ShipView::layout(&m, 2);
        let (mut a, mut b) = (Canvas::default(), Canvas::default());
        v.render(&m, Some(ShipHit::GiveGift), &mut a);
        v.render(&m, Some(ShipHit::GiveGift), &mut b);
        assert_eq!(a, b);
    }
}
