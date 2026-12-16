//! Rocky's ship *Blip-A*: the app window he lives in, with a minimizable trophy shelf.
//!
//! The ship is no box: it is the hull of `assets/ship/blip_a_hull.png`, an open "H" of
//! bronze fin-towers and filament wings (410 x 260 at 1x, the same pixel grid as Rocky's
//! 96 px tiles), and half of its window is open desktop. Its parts sit exactly where
//! `blip_a_layout.json` says:
//!
//! ```text
//!            ^    i    ^   i
//!      =====[ deck: Rocky's roof ]===== ,      y = 31: he walks here
//!  ~~~~~~  (vial)  (prism)  (tape) (-)(x) ~~~  three trophy pods, the control crystals
//!  ~~~~~ /=============================\ ~~~~
//!       <  Lab Partner 52/80 ====-- Fav  >     the hub: bond, the hovered trophy,
//!       <  "Tape measure! Rocky ..."     >     and the action bar
//!        \ [Call][Focus][Gift][Set][Min]/
//!  ~~~~~~~ (ship)  (badge)  (chart)  ~~~~~~~~  three more pods
//!            V       |       V
//! ```
//!
//! The shell opens it (`Output::ShowShip`), renders it with [`ShipView::render`] on every
//! model or hover change, and maps the cursor with [`ShipView::hit`]: pixels without hull
//! are the desktop's, and whatever is hull but no control drags the ship. The bronze deck
//! Rocky stands on is [`ShipView::roof_rect_local`]. Hull and trophies are scaled by his
//! integer scale with hard pixels; text is set at full resolution on top.

use std::sync::OnceLock;

use crate::assets;
use crate::geom::{IRect, IVec2};
use crate::gfx::raster::{Canvas, Mask, Rgba, premul};
use crate::gfx::sprites::decode_png;
use crate::gfx::text;
use crate::io::{ShipViewModel, TrophyId};
use crate::mind::bond::{TIERS, level_for};

// The palette of the hull picture.
/// The hub's flat obsidian face `#0F161C`.
pub const HUB: Rgba = [0x0F, 0x16, 0x1C, 0xFF];
/// Dark crystal: the control crystals and the buttons `#1B2A33`.
const GLASS: Rgba = [0x1B, 0x2A, 0x33, 0xFF];
const GLASS_HOVER: Rgba = [0x2A, 0x4B, 0x50, 0xFF];
const CLOSE_HOVER: Rgba = [0x9C, 0x3A, 0x2A, 0xFF];
/// Xenonite teal, from shade to glint.
const TEAL_DARK: Rgba = [0x1F, 0x5A, 0x52, 0xFF];
pub const TEAL: Rgba = [0x51, 0x9E, 0x88, 0xFF];
const TEAL_LIGHT: Rgba = [0x74, 0xC0, 0xA4, 0xFF];
/// Luminous verdigris: whatever the cursor is on lights up in it.
pub const LUMINOUS: Rgba = [0x5D, 0xF0, 0xCF, 0xFF];
/// Bronze, and its gold edge.
const BRONZE: Rgba = [0xDC, 0x9A, 0x38, 0xFF];
pub const GOLD: Rgba = [0xFF, 0xD6, 0x5C, 0xFF];
const SEAM: Rgba = [0x3A, 0x4A, 0x50, 0xFF];
const WELL: Rgba = [0x08, 0x0C, 0x10, 0xFF];
/// The inside of a hovered pod (dark otherwise, as in the picture).
const POD_LIT: Rgba = [0x24, 0x52, 0x4C, 0xFF];
/// A locked trophy is this dark shape...
pub const SILHOUETTE: Rgba = [0x16, 0x1E, 0x1D, 0xFF];
/// ...with this faint rim.
pub const SILHOUETTE_RIM: Rgba = [0x3B, 0x84, 0x79, 0xFF];
/// Bright text `#F2E8D8`.
pub const INK: Rgba = [0xF2, 0xE8, 0xD8, 0xFF];
/// Dim text.
pub const DIM_INK: Rgba = [0xA3, 0xAE, 0xAA, 0xFF];
const DARK_INK: Rgba = [0x1E, 0x15, 0x10, 0xFF];

/// What a locked trophy is called.
pub const LOCKED_NAME: &str = "???";
/// What the hub says while the cursor is elsewhere.
pub const DEFAULT_HINT: &str = "Hover a trophy · Drag hull to move";

// `assets/ship/blip_a_layout.json`, in 1x px (the tests compare every number).
/// Window width, 1x.
pub const SHIP_W_1X: i32 = 410;
/// Window height, 1x.
pub const SHIP_H_1X: i32 = 260;
/// The walkable top edge of the bronze deck, 1x: Rocky's floor line up here.
pub const ROOF_Y_1X: i32 = 31;
pub const ROOF_LEFT_1X: i32 = 130;
pub const ROOF_RIGHT_1X: i32 = 300;
/// Down to here the fin-towers under the deck are solid, 1x (some keels reach further).
pub const KEEL_Y_1X: i32 = 229;
/// Pod centres in [`TrophyId::ALL`] order, 1x.
pub const PODS_1X: [IVec2; 6] = [
    IVec2::new(160, 66),
    IVec2::new(215, 62),
    IVec2::new(270, 69),
    IVec2::new(161, 185),
    IVec2::new(215, 191),
    IVec2::new(269, 182),
];
/// A pod's dark alcove is a flat-top hexagon of this circumradius, 1x...
pub const ALCOVE_R_1X: f32 = 17.0;
/// ...and this one includes its collar.
pub const COLLAR_R_1X: f32 = 25.0;
/// The teal ring between the two ends here.
const RING_R_1X: f32 = 21.0;
/// Edge of a trophy picture, 1x.
pub const TROPHY_1X: i32 = 32;
/// The upright rectangle inside the hub's face, 1x.
pub const HUB_RECT_1X: IRect = IRect::from_xywh(148, 101, 134, 49);
pub const MINIMIZE_1X: IVec2 = IVec2::new(301, 49);
pub const CLOSE_1X: IVec2 = IVec2::new(317, 49);
/// A crystal is only 4 px in radius; clicks count this far out, 1x.
pub const CRYSTAL_HIT_R_1X: i32 = 7;
/// The action bar (the layout has its centre), 1x.
pub const ACTION_BAR_1X: IRect = IRect::from_xywh(215 - 64, 143 - 5, 128, 10);

const BUTTON_GAP: i32 = 2;
/// Button widths in [`ACTIONS`] order; with the gaps they fill the bar.
const BUTTON_W: [i32; 5] = [32, 26, 21, 20, 21];
/// The status line's row in the hub, 1x.
const STATUS_TOP: i32 = 102;
const STATUS_H: i32 = 10;
/// The text under it, between the two gems in the hub's corners, 1x.
const INFO_1X: IRect = IRect::new(141, 113, 289, 137);
/// The most text lines that fit there.
pub const INFO_LINES: usize = 3;
/// A spot on the hub's frame that is nothing but hull, 1x.
const GRAB_1X: IVec2 = IVec2::new(215, 93);

/// Text sizes, 1x (doubled at 100 % DPI).
pub const BODY_FONT_1X: f32 = 5.5;
pub const SMALL_FONT_1X: f32 = 5.0;

/// What the cursor is over in the ship window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShipHit {
    /// Bare hull: drag to move the ship.
    TitleBar,
    /// The `[–]` crystal, or the action bar's "Min": tuck the ship away.
    Minimize,
    /// The `[×]` crystal: close (the shell treats it like minimize).
    Close,
    Trophy(TrophyId),
    /// "Call" / "On Ship!".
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

/// The label of action-bar button `hit` ("Call" reads "On Ship!" while Rocky is aboard).
pub fn action_label(hit: ShipHit, rocky_on_ship: bool) -> &'static str {
    match hit {
        ShipHit::CallRocky if rocky_on_ship => "On Ship!",
        ShipHit::CallRocky => "Call",
        ShipHit::StartFocus => "Focus",
        ShipHit::GiveGift => "Gift",
        ShipHit::OpenSettings => "Set",
        ShipHit::Minimize => "Min",
        _ => "",
    }
}

/// What the hub says about a hovered control.
fn action_info(hit: ShipHit, model: &ShipViewModel) -> String {
    match hit {
        ShipHit::Minimize => "Tuck Blip-A away. Rocky hops down to the taskbar.".into(),
        ShipHit::Close => "Close Blip-A. Trophies stay safe aboard!".into(),
        ShipHit::CallRocky if model.rocky_on_ship => "Rocky is aboard! Click to say hello.".into(),
        ShipHit::CallRocky => "Rocky builds a ladder and climbs aboard.".into(),
        ShipHit::StartFocus if !model.focus_label.is_empty() => {
            format!("{}. Click to stop.", model.focus_label)
        }
        ShipHit::StartFocus => format!(
            "Start a focus sprint together. {} done so far!",
            model.focus_sessions
        ),
        ShipHit::GiveGift => "Give Rocky a gift. Some are his favorites!".into(),
        ShipHit::OpenSettings => "Open Rocky's settings.".into(),
        ShipHit::TitleBar | ShipHit::Trophy(_) => String::new(),
    }
}

/// The hull picture at 1x, premultiplied BGRA; alpha is 0 or 255 everywhere.
pub fn hull() -> &'static Canvas {
    static HULL: OnceLock<Canvas> = OnceLock::new();
    HULL.get_or_init(|| decode(assets::SHIP_HULL_PNG))
}

/// The picture of trophy `id` at 1x (32 x 32).
pub fn trophy_picture(id: TrophyId) -> &'static Canvas {
    static TROPHIES: OnceLock<[Canvas; 6]> = OnceLock::new();
    &TROPHIES.get_or_init(|| assets::TROPHY_PNGS.map(decode))[id.index()]
}

fn decode(png: &[u8]) -> Canvas {
    let f = decode_png(png).expect("the embedded ship pictures decode (see the tests)");
    Canvas {
        w: f.w,
        h: f.h,
        px: f.px,
    }
}

/// Is the middle of pixel `p` inside the flat-top hexagon of circumradius `r` around the
/// corner point `c`?
fn in_hexagon(p: IVec2, c: IVec2, r: f32) -> bool {
    let root3 = 3f32.sqrt();
    let dx = ((p.x - c.x) as f32 + 0.5).abs();
    let dy = ((p.y - c.y) as f32 + 0.5).abs();
    dy <= r * root3 / 2.0 && dx * root3 + dy <= r * root3
}

/// Is the middle of pixel `p` within `r` of the corner point `c`?
fn in_circle(p: IVec2, c: IVec2, r: i32) -> bool {
    let (dx, dy) = (2 * (p.x - c.x) + 1, 2 * (p.y - c.y) + 1);
    dx * dx + dy * dy <= 4 * r * r
}

/// The box around the hexagon of circumradius `r` around `c`.
fn hexagon_box(c: IVec2, r: f32) -> IRect {
    let (w, h) = (r.ceil() as i32, (r * 3f32.sqrt() / 2.0).ceil() as i32);
    IRect::new(c.x - w, c.y - h, c.x + w, c.y + h)
}

/// The action bar's buttons in [`ACTIONS`] order, 1x.
fn buttons() -> [IRect; 5] {
    let mut x = ACTION_BAR_1X.left;
    BUTTON_W.map(|w| {
        let r = IRect::from_xywh(x, ACTION_BAR_1X.top, w, ACTION_BAR_1X.height());
        x += w + BUTTON_GAP;
        r
    })
}

/// The control on 1x pixel `p`, if there is one.
fn control_at(p: IVec2) -> Option<ShipHit> {
    for (hit, c) in [(ShipHit::Minimize, MINIMIZE_1X), (ShipHit::Close, CLOSE_1X)] {
        if in_circle(p, c, CRYSTAL_HIT_R_1X) {
            return Some(hit);
        }
    }
    if let Some(i) = buttons().iter().position(|r| r.contains(p)) {
        return Some(ACTIONS[i]);
    }
    TrophyId::ALL
        .into_iter()
        .zip(PODS_1X)
        .find(|&(_, c)| in_hexagon(p, c, COLLAR_R_1X))
        .map(|(id, _)| ShipHit::Trophy(id))
}

fn px(font_1x: f32, scale: u32) -> f32 {
    font_1x * scale as f32
}

/// The ship at one integer scale; re-render it whenever the model or the hover changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShipView {
    scale: u32,
}

impl ShipView {
    pub fn new(scale: u32) -> Self {
        Self {
            scale: scale.max(1),
        }
    }

    /// Canvas size in px.
    pub fn size(&self) -> IVec2 {
        let s = self.scale as i32;
        IVec2::new(SHIP_W_1X * s, SHIP_H_1X * s)
    }

    /// The integer scale this view draws at.
    pub fn scale(&self) -> u32 {
        self.scale
    }

    fn scaled(&self, r: IRect) -> IRect {
        let s = self.scale as i32;
        IRect::new(r.left * s, r.top * s, r.right * s, r.bottom * s)
    }

    /// The part of the canvas Rocky's world knows: its top edge is the bronze deck he walks
    /// on, exactly as long as the deck, and it reaches down to where the towers under it
    /// end. The shell sends it (in screen px) as `Input::ShipOpened` and `ShipMoved`.
    pub fn roof_rect_local(&self) -> IRect {
        self.scaled(IRect::new(
            ROOF_LEFT_1X,
            ROOF_Y_1X,
            ROOF_RIGHT_1X,
            KEEL_Y_1X,
        ))
    }

    /// Canvas-local rectangle of the hub's text field (status, info and action bar).
    pub fn hub_rect(&self) -> IRect {
        self.scaled(HUB_RECT_1X)
    }

    /// Canvas-local box around control `hit` (for `Minimize`, the crystal's); the middle of
    /// it always hits. `None` for `TitleBar`, which is all the rest of the hull.
    pub fn hit_rect(&self, hit: ShipHit) -> Option<IRect> {
        let crystal = |c: IVec2| IRect::new(c.x, c.y, c.x, c.y).inflate(7, 7);
        let r = match hit {
            ShipHit::TitleBar => return None,
            ShipHit::Minimize => crystal(MINIMIZE_1X),
            ShipHit::Close => crystal(CLOSE_1X),
            ShipHit::Trophy(id) => hexagon_box(PODS_1X[id.index()], ALCOVE_R_1X),
            action => {
                let i = ACTIONS.iter().position(|&a| a == action)?;
                buttons()[i]
            }
        };
        Some(self.scaled(r))
    }

    /// Canvas-local rectangles of the action bar's buttons, in [`ACTIONS`] order.
    pub fn action_rects(&self) -> [IRect; 5] {
        buttons().map(|r| self.scaled(r))
    }

    /// A canvas-local point on bare hull, good to drag the ship by.
    pub fn grab_point(&self) -> IVec2 {
        let s = self.scale as i32;
        IVec2::new(GRAB_1X.x * s + s / 2, GRAB_1X.y * s + s / 2)
    }

    /// What is under canvas-local point `p`: nothing (`None`) wherever the hull has a hole,
    /// a control, or else bare hull ([`ShipHit::TitleBar`]).
    pub fn hit(&self, p: IVec2) -> Option<ShipHit> {
        let s = self.scale as i32;
        let at = IVec2::new(p.x.div_euclid(s), p.y.div_euclid(s));
        if hull().alpha(at.x, at.y) == 0 {
            return None;
        }
        Some(control_at(at).unwrap_or(ShipHit::TitleBar))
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

    /// The hub's text for `hover`: an optional heading and the body, wrapped and at most
    /// [`INFO_LINES`] lines together (the last one ends in "…" if something did not fit).
    /// A trophy shows its name and quote (or "???" and how to unlock it), a control what it
    /// does, and bare hull or nothing the default hint.
    pub fn info_lines(
        &self,
        model: &ShipViewModel,
        hover: Option<ShipHit>,
    ) -> (Option<String>, Vec<String>) {
        let (heading, body) = match hover {
            Some(ShipHit::Trophy(id)) => match model.trophy(id) {
                Some(t) if t.unlocked => (
                    Some(t.name.clone()),
                    format!("\u{201C}{}\u{201D}", t.rocky_quote),
                ),
                Some(t) => (
                    Some(format!("{LOCKED_NAME}  Locked")),
                    format!("{}.", t.unlock_hint),
                ),
                None => (None, String::new()),
            },
            Some(hit) if hit != ShipHit::TitleBar => (None, action_info(hit, model)),
            _ => {
                let heading = if !model.focus_label.is_empty() {
                    Some(model.focus_label.clone())
                } else if model.rocky_on_ship {
                    Some("Rocky is aboard!".to_owned())
                } else {
                    None
                };
                let stats = format!(
                    "Best streak {} · Focus sprints {}",
                    model.best_streak, model.focus_sessions
                );
                (heading, format!("{DEFAULT_HINT}\n{stats}"))
            }
        };
        let max_w = (INFO_1X.width() * self.scale as i32) as u32;
        let fpx = px(BODY_FONT_1X, self.scale);
        let heading = heading.map(|h| fit_line(&h, fpx, max_w));
        let mut lines = text::wrap(&body, fpx, max_w);
        let room = INFO_LINES - usize::from(heading.is_some());
        if lines.len() > room {
            lines.truncate(room);
            if let Some(last) = lines.last_mut() {
                *last = ellipsize(last, fpx, max_w);
            }
        }
        (heading, lines)
    }

    /// Draw the ship into `dst` (reset to [`ShipView::size`]), highlighting `hover`.
    /// Every pixel without hull stays fully transparent.
    pub fn render(&self, model: &ShipViewModel, hover: Option<ShipHit>, dst: &mut Canvas) {
        let mut small = hull().clone();
        for id in TrophyId::ALL {
            let unlocked = model.trophy(id).is_some_and(|t| t.unlocked);
            draw_pod(&mut small, id, unlocked, hover == Some(ShipHit::Trophy(id)));
        }
        draw_crystal(&mut small, ShipHit::Minimize, hover);
        draw_crystal(&mut small, ShipHit::Close, hover);
        for (hit, r) in ACTIONS.into_iter().zip(buttons()) {
            let hot = hover == Some(hit);
            // Calling Rocky is what a ship without him is for.
            let call = hit == ShipHit::CallRocky;
            let (fill, border) = match (hot, call, model.rocky_on_ship) {
                (true, true, false) => (GOLD, INK),
                (true, ..) => (GLASS_HOVER, LUMINOUS),
                (false, true, false) => (BRONZE, GOLD),
                (false, true, true) => (TEAL_DARK, TEAL_LIGHT),
                _ => (GLASS, TEAL),
            };
            small.rounded_rect(r, 2, fill, Some(border));
        }
        let status = Status::new(model, self.scale);
        status.draw_1x(&mut small);

        let s = self.scale;
        dst.reset(small.w * s, small.h * s);
        dst.blit_scaled(&small, IVec2::ZERO, s);

        status.draw_text(dst, s);
        self.draw_info(model, hover, dst);
        let fpx = px(SMALL_FONT_1X, s);
        for (hit, r) in ACTIONS.into_iter().zip(self.action_rects()) {
            let hot = hover == Some(hit);
            let ink = match (hit, model.rocky_on_ship, hot) {
                (ShipHit::CallRocky, false, _) => DARK_INK,
                (_, _, true) => GOLD,
                _ => INK,
            };
            let label = action_label(hit, model.rocky_on_ship);
            let y = centred_y(r, fpx);
            text::draw_text_centered(dst, label, r.left, r.width(), y, fpx, ink);
        }
    }

    fn draw_info(&self, model: &ShipViewModel, hover: Option<ShipHit>, dst: &mut Canvas) {
        let (heading, lines) = self.info_lines(model, hover);
        let fpx = px(BODY_FONT_1X, self.scale);
        let lh = text::line_height(fpx) as i32;
        let area = self.scaled(INFO_1X);
        let rows = lines.len() + usize::from(heading.is_some());
        let mut y = area.top + (area.height() - lh * rows as i32) / 2;
        if let Some(h) = heading {
            let ink = match hover {
                Some(ShipHit::Trophy(id)) if !model.trophy(id).is_some_and(|t| t.unlocked) => {
                    TEAL_LIGHT
                }
                Some(ShipHit::Trophy(_)) => GOLD,
                _ => LUMINOUS,
            };
            text::draw_text_centered(dst, &h, area.left, area.width(), y, fpx, ink);
            y += lh;
        }
        let idle = matches!(hover, None | Some(ShipHit::TitleBar));
        for (i, line) in lines.iter().enumerate() {
            let ink = if idle && i > 0 { DIM_INK } else { INK };
            text::draw_text_centered(dst, line, area.left, area.width(), y, fpx, ink);
            y += lh;
        }
    }
}

/// The y at which a line of text of size `fpx` is centred in `r`.
fn centred_y(r: IRect, fpx: f32) -> i32 {
    r.top + (r.height() - text::line_height(fpx) as i32) / 2
}

/// The hub's top line: `(Lab Partner) 52/80 [=====----] Fav 2/4`.
struct Status {
    title: String,
    caption: String,
    favorites: String,
    fraction: f32,
    /// 1x.
    badge: IRect,
    caption_x: i32,
    bar: IRect,
    favorites_x: i32,
}

impl Status {
    const GAP: i32 = 4;

    fn new(model: &ShipViewModel, scale: u32) -> Self {
        let width = |s: &str, font: f32| {
            let w = text::measure(s, px(font, scale)).0 as i32;
            (w + scale as i32 - 1) / scale as i32
        };
        let (fraction, caption) = ShipView::progress(model);
        let favorites = format!("Fav {}/{}", model.favorites_found, model.favorites_total);
        let title = fit_line(&model.bond_title, px(SMALL_FONT_1X, scale), 48 * scale);
        let (left, right) = (HUB_RECT_1X.left, HUB_RECT_1X.right);
        let badge_w = width(&title, SMALL_FONT_1X) + 6;
        let badge = IRect::from_xywh(left - 4, STATUS_TOP, badge_w, STATUS_H);
        let caption_x = badge.right + Self::GAP;
        let favorites_x = right + 4 - width(&favorites, SMALL_FONT_1X);
        let bar = IRect::new(
            caption_x + width(&caption, SMALL_FONT_1X) + Self::GAP,
            STATUS_TOP + 3,
            favorites_x - Self::GAP,
            STATUS_TOP + STATUS_H - 2,
        );
        Self {
            title,
            caption,
            favorites,
            fraction,
            badge,
            caption_x,
            bar,
            favorites_x,
        }
    }

    fn draw_1x(&self, c: &mut Canvas) {
        c.rounded_rect(self.badge, 2, TEAL_DARK, Some(TEAL));
        if self.bar.width() < 6 {
            return;
        }
        c.fill_rect(self.bar, SEAM);
        let inner = self.bar.inflate(-1, -1);
        c.fill_rect(inner, WELL);
        let w = (inner.width() as f32 * self.fraction).round() as i32;
        let fill = IRect::from_xywh(inner.left, inner.top, w, inner.height());
        c.fill_rect(fill, BRONZE);
        c.fill_rect(IRect::from_xywh(fill.left, fill.top, w, 1), GOLD);
    }

    fn draw_text(&self, dst: &mut Canvas, scale: u32) {
        let s = scale as i32;
        let fpx = px(SMALL_FONT_1X, scale);
        let row = IRect::new(0, STATUS_TOP * s, 1, (STATUS_TOP + STATUS_H) * s);
        let y = centred_y(row, fpx);
        let (x, w) = (self.badge.left * s, self.badge.width() * s);
        text::draw_text_centered(dst, &self.title, x, w, y, fpx, INK);
        text::draw_text(dst, &self.caption, self.caption_x * s, y, fpx, GOLD);
        text::draw_text(dst, &self.favorites, self.favorites_x * s, y, fpx, INK);
    }
}

/// Put trophy `id` into its pod: in colour when `unlocked`, else a dark shape with a faint
/// rim. A hovered pod lights up, ring and all.
fn draw_pod(c: &mut Canvas, id: TrophyId, unlocked: bool, hot: bool) {
    let centre = PODS_1X[id.index()];
    if hot {
        let dark = c.pixel(centre.x, centre.y);
        let area = hexagon_box(centre, RING_R_1X);
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                let p = IVec2::new(x, y);
                let at = c.pixel(x, y);
                if !in_hexagon(p, centre, RING_R_1X) {
                    continue;
                }
                if at == dark {
                    c.put(x, y, premul(POD_LIT));
                } else if at[1] > at[2] {
                    // The teal ring (bronze and outlines have more red than green).
                    let top = y < centre.y;
                    c.put(x, y, premul(if top { LUMINOUS } else { GOLD }));
                }
            }
        }
    }
    let picture = trophy_picture(id);
    let at = centre - IVec2::new(TROPHY_1X / 2, TROPHY_1X / 2);
    // A margin of one pixel for the rim.
    let mut shape = Mask::new(picture.w + 2, picture.h + 2);
    for y in 0..picture.h as i32 {
        for x in 0..picture.w as i32 {
            if picture.alpha(x, y) != 0 {
                shape.set(x + 1, y + 1, true);
            }
        }
    }
    let mut rim = shape.dilate();
    rim.subtract(&shape);
    let origin = at - IVec2::new(1, 1);
    // The rim stays on the pod's dark inside: never on its ring, never off the hull.
    let mut inside = Mask::new(rim.w, rim.h);
    for y in 0..rim.h as i32 {
        for x in 0..rim.w as i32 {
            let on = in_hexagon(origin + IVec2::new(x, y), centre, ALCOVE_R_1X);
            inside.set(x, y, on && rim.get(x, y));
        }
    }
    match (unlocked, hot) {
        (true, true) => inside.paint(c, origin, GOLD),
        (true, false) => {}
        (false, true) => inside.paint(c, origin, LUMINOUS),
        (false, false) => inside.paint(c, origin, SILHOUETTE_RIM),
    }
    if unlocked {
        c.alpha_over(picture, at);
    } else {
        shape.paint(c, origin, SILHOUETTE);
    }
}

/// The glyph of a control crystal (and its light, when hovered).
fn draw_crystal(c: &mut Canvas, hit: ShipHit, hover: Option<ShipHit>) {
    let hot = hover == Some(hit);
    let at = if hit == ShipHit::Close {
        CLOSE_1X
    } else {
        MINIMIZE_1X
    };
    if hot {
        let glass = premul(GLASS);
        let lit = premul(if hit == ShipHit::Close {
            CLOSE_HOVER
        } else {
            TEAL
        });
        for y in at.y - 5..at.y + 5 {
            for x in at.x - 5..at.x + 5 {
                if c.pixel(x, y) == glass {
                    c.put(x, y, lit);
                }
            }
        }
    }
    let ink = if hot { INK } else { LUMINOUS };
    let mut dot = |x: i32, y: i32| c.put(at.x + x, at.y + y, premul(ink));
    for i in -2..2 {
        if hit == ShipHit::Close {
            dot(i, i);
            dot(i, -1 - i);
        } else {
            dot(i, 0);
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

    /// Everything the cursor can be on, and nothing at all.
    fn hovers() -> Vec<Option<ShipHit>> {
        let mut all = vec![None, Some(ShipHit::TitleBar), Some(ShipHit::Close)];
        all.extend(ACTIONS.map(Some));
        all.extend(TrophyId::ALL.map(|id| Some(ShipHit::Trophy(id))));
        all
    }

    fn centre(r: IRect) -> IVec2 {
        IVec2::new((r.left + r.right) / 2, (r.top + r.bottom) / 2)
    }

    fn rendered(v: &ShipView, m: &ShipViewModel, hover: Option<ShipHit>) -> Canvas {
        let mut c = Canvas::default();
        v.render(m, hover, &mut c);
        c
    }

    #[test]
    fn the_constants_are_the_layout_files() {
        let l: serde_json::Value = serde_json::from_str(assets::SHIP_LAYOUT_JSON).unwrap();
        let int = |v: &serde_json::Value| v.as_i64().unwrap() as i32;
        assert_eq!(l["pixel_scale_1x"], true);
        assert_eq!(
            (int(&l["width"]), int(&l["height"])),
            (SHIP_W_1X, SHIP_H_1X)
        );
        assert_eq!(int(&l["roof_y"]), ROOF_Y_1X);
        assert_eq!(int(&l["roof_left"]), ROOF_LEFT_1X);
        assert_eq!(int(&l["roof_right"]), ROOF_RIGHT_1X);
        assert_eq!(int(&l["trophy_size"]), TROPHY_1X);
        let pods = l["trophy_pods"].as_array().unwrap();
        assert_eq!(pods.len(), 6);
        for ((pod, id), at) in pods.iter().zip(TrophyId::ALL).zip(PODS_1X) {
            assert_eq!(IVec2::new(int(&pod["cx"]), int(&pod["cy"])), at, "{id:?}");
            // Same order as the enum: "astrophage_vial" is `AstrophageVial`.
            let name = pod["id"].as_str().unwrap().replace('_', "");
            assert_eq!(name, format!("{id:?}").to_lowercase());
        }
        let r = |key: &str| l["pod_shape"][key].as_f64().unwrap() as f32;
        assert_eq!(r("alcove_circumradius"), ALCOVE_R_1X);
        assert_eq!(r("collar_circumradius"), COLLAR_R_1X);
        let hub: Vec<i32> = l["hub_rect"].as_array().unwrap().iter().map(int).collect();
        assert_eq!(
            IRect::from_xywh(hub[0], hub[1], hub[2], hub[3]),
            HUB_RECT_1X
        );
        let at = |key: &str| int(&l["controls_anchor"][key]);
        assert_eq!(
            IVec2::new(at("minimize_cx"), at("minimize_cy")),
            MINIMIZE_1X
        );
        assert_eq!(IVec2::new(at("close_cx"), at("close_cy")), CLOSE_1X);
        let (w, h) = (at("action_bar_w"), at("action_bar_h"));
        let bar = IRect::from_xywh(
            at("action_bar_cx") - w / 2,
            at("action_bar_y") - h / 2,
            w,
            h,
        );
        assert_eq!(bar, ACTION_BAR_1X);
        assert!(HUB_RECT_1X.contains_rect(&bar));
    }

    #[test]
    fn the_pictures_are_on_the_1x_grid_with_hard_edges() {
        let h = hull();
        assert_eq!(h.size(), IVec2::new(SHIP_W_1X, SHIP_H_1X));
        assert!(
            h.px.as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[3] == 255 || *p == [0; 4])
        );
        let open = h.px.as_chunks::<4>().0.iter().filter(|p| p[3] == 0).count();
        let share = open as f32 / (SHIP_W_1X * SHIP_H_1X) as f32;
        assert!((0.50..0.51).contains(&share), "{share} is open desktop");
        for id in TrophyId::ALL {
            let t = trophy_picture(id);
            assert_eq!(t.size(), IVec2::new(TROPHY_1X, TROPHY_1X), "{id:?}");
            assert!(t.count_ink() > 150, "{id:?} has a real shape");
            assert!(
                t.px.as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| p[3] == 255 || *p == [0; 4])
            );
        }
    }

    #[test]
    fn size_scales_with_the_integer_scale() {
        let m = model(&[], false);
        for s in 1..=4 {
            let v = ShipView::new(s);
            assert_eq!(v.size(), IVec2::new(410 * s as i32, 260 * s as i32));
            assert_eq!(rendered(&v, &m, None).size(), v.size());
        }
        assert_eq!(ShipView::new(0).scale(), 1);
        assert_eq!(ShipView::new(2).size(), IVec2::new(820, 520));
    }

    #[test]
    fn the_roof_is_the_bronze_deck_to_the_pixel() {
        let r = ShipView::new(2).roof_rect_local();
        assert_eq!((r.left, r.top, r.right), (260, 62, 600));
        let h = hull();
        for x in ROOF_LEFT_1X..ROOF_RIGHT_1X {
            assert_eq!(h.alpha(x, ROOF_Y_1X), 255, "a hole in the deck at {x}");
        }
        // The deck is bronze right under its outline, all along.
        for x in ROOF_LEFT_1X + 2..ROOF_RIGHT_1X - 2 {
            let [b, g, r, _] = h.pixel(x, ROOF_Y_1X + 1);
            assert!(r > 150 && g > 100 && b < 140, "column {x}: {r} {g} {b}");
        }
        // The towers under it are solid down to the keel line, but for the gaps between.
        let solid = (ROOF_LEFT_1X..ROOF_RIGHT_1X)
            .filter(|&x| (KEEL_Y_1X - 30..SHIP_H_1X).any(|y| h.alpha(x, y) != 0))
            .count();
        assert!(solid > 150, "{solid} columns");
    }

    #[test]
    fn only_hull_pixels_are_ever_hit() {
        for s in 1..=3 {
            let v = ShipView::new(s);
            let size = v.size();
            for y in -2..size.y + 2 {
                for x in -2..size.x + 2 {
                    let s = s as i32;
                    let solid = hull().alpha(x.div_euclid(s), y.div_euclid(s)) != 0;
                    assert_eq!(v.hit(IVec2::new(x, y)).is_some(), solid, "({x}, {y}) @{s}");
                }
            }
        }
        // The corners, the channels between the wings, and the gaps between the towers.
        let v = ShipView::new(2);
        for (x, y) in [
            (0, 0),
            (819, 0),
            (0, 519),
            (819, 519),
            (100, 260),
            (740, 260),
            (376, 124),
            (376, 450),
        ] {
            assert_eq!(v.hit(IVec2::new(x, y)), None, "({x}, {y})");
        }
    }

    #[test]
    fn every_control_is_hit_at_its_centre_and_the_rest_drags() {
        for s in 1..=4 {
            let v = ShipView::new(s);
            for hit in hovers().into_iter().flatten() {
                match v.hit_rect(hit) {
                    Some(r) => assert_eq!(v.hit(centre(r)), Some(hit), "{hit:?} @{s}"),
                    None => assert_eq!(hit, ShipHit::TitleBar),
                }
            }
            for (hit, r) in ACTIONS.into_iter().zip(v.action_rects()) {
                for p in [
                    r.top_left(),
                    centre(r),
                    r.bottom_center() - IVec2::new(0, 1),
                ] {
                    assert_eq!(v.hit(p), Some(hit), "{hit:?} @{s}");
                }
            }
            assert_eq!(v.hit(v.grab_point()), Some(ShipHit::TitleBar));
        }
        let v = ShipView::new(2);
        // The deck, both wings, the hub's text and its frame are handles.
        for (x, y) in [
            (430, 66),
            (120, 120),
            (820 - 180, 148),
            (430, 250),
            (430, 188),
        ] {
            assert_eq!(
                v.hit(IVec2::new(x, y)),
                Some(ShipHit::TitleBar),
                "({x}, {y})"
            );
        }
    }

    #[test]
    fn the_small_crystals_are_easy_to_hit_and_never_mixed_up() {
        let v = ShipView::new(2);
        for (hit, c) in [(ShipHit::Minimize, (602, 98)), (ShipHit::Close, (634, 98))] {
            for (dx, dy) in [
                (0, 0),
                (12, 0),
                (-13, 0),
                (0, 12),
                (0, -13),
                (9, 9),
                (-9, -9),
            ] {
                let p = IVec2::new(c.0 + dx, c.1 + dy);
                assert_eq!(v.hit(p), Some(hit), "{hit:?} + ({dx}, {dy})");
            }
        }
    }

    #[test]
    fn controls_never_overlap() {
        let mut boxes: Vec<(String, IRect)> = Vec::new();
        let v = ShipView::new(1);
        for hit in hovers().into_iter().flatten() {
            if let Some(r) = v.hit_rect(hit) {
                boxes.push((format!("{hit:?}"), r));
            }
        }
        boxes.push(("Min".into(), v.action_rects()[4]));
        assert_eq!(boxes.len(), 2 + 6 + 5);
        for (i, (a, ra)) in boxes.iter().enumerate() {
            assert!(hull().rect().contains_rect(ra), "{a}");
            for (b, rb) in &boxes[i + 1..] {
                assert!(ra.intersection(rb).is_none(), "{a} overlaps {b}");
            }
        }
        let last = v.action_rects()[4];
        assert_eq!(last.right, ACTION_BAR_1X.right, "the buttons fill the bar");
    }

    #[test]
    fn rendering_never_paints_outside_the_hull() {
        for s in 1..=3 {
            let v = ShipView::new(s);
            for hover in hovers() {
                for unlocked in [&[][..], &TrophyId::ALL[..]] {
                    let c = rendered(&v, &model(unlocked, true), hover);
                    for y in 0..c.h as i32 {
                        for x in 0..c.w as i32 {
                            let want = hull().alpha(x / s as i32, y / s as i32);
                            assert_eq!(c.alpha(x, y), want, "{hover:?} ({x}, {y}) @{s}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_label_fits_its_place() {
        let widths = |v: &ShipView, m: &ShipViewModel| {
            let s = v.scale();
            let fpx = px(SMALL_FONT_1X, s);
            for on_ship in [false, true] {
                for (hit, r) in ACTIONS.into_iter().zip(v.action_rects()) {
                    let w = text::measure(action_label(hit, on_ship), fpx).0 as i32;
                    assert!(w <= r.width() - 2 * s as i32, "{hit:?} is {w} px @{s}");
                    assert!(text::line_height(fpx) as i32 <= r.height(), "{hit:?} @{s}");
                }
            }
            let st = Status::new(m, s);
            assert_eq!(st.title, m.bond_title, "@{s}");
            assert!(
                st.bar.width() >= 24,
                "{}: bar {:?} @{s}",
                m.bond_title,
                st.bar
            );
            assert!(st.badge.left >= 141 && st.favorites_x < 289);
        };
        for s in 2..=4 {
            for (points, title) in TIERS {
                let mut m = ShipViewModel {
                    bond_title: title.to_owned(),
                    bond_points: points + 9,
                    next_tier_points: TIERS.iter().map(|t| t.0).find(|&p| p > points),
                    ..model(&TrophyId::ALL, true)
                };
                widths(&ShipView::new(s), &m);
                m.favorites_found = 4;
                widths(&ShipView::new(s), &m);
            }
        }
    }

    #[test]
    fn the_hub_tells_the_quote_or_the_hint_in_full() {
        for s in 2..=4 {
            let v = ShipView::new(s);
            let m = model(&[TrophyId::TapeMeasure], false);
            let (name, quote) = v.info_lines(&m, Some(ShipHit::Trophy(TrophyId::TapeMeasure)));
            assert_eq!(name.as_deref(), Some("Tape Measure"));
            assert!(quote[0].starts_with('\u{201C}'), "{quote:?}");
            let (name, hint) = v.info_lines(&m, Some(ShipHit::Trophy(TrophyId::XenonitePrism)));
            assert!(name.unwrap().starts_with(LOCKED_NAME));
            assert!(hint.join(" ").contains("Question Friend"), "{hint:?}");
            let (none, idle) = v.info_lines(&m, None);
            assert_eq!((none, idle[0].as_str()), (None, DEFAULT_HINT));
            assert_eq!(v.info_lines(&m, Some(ShipHit::TitleBar)).1, idle);

            let room = INFO_1X.height() * s as i32;
            let width = (INFO_1X.width() * s as i32) as u32;
            for on_ship in [false, true] {
                for unlocked in [&[][..], &TrophyId::ALL[..]] {
                    for label in ["", "Focus 18:42"] {
                        let m = ShipViewModel {
                            focus_label: label.to_owned(),
                            ..model(unlocked, on_ship)
                        };
                        for hover in hovers() {
                            let (head, lines) = v.info_lines(&m, hover);
                            let fpx = px(BODY_FONT_1X, s);
                            assert!(!lines.is_empty());
                            let rows = lines.len() + usize::from(head.is_some());
                            let h = text::line_height(fpx) as i32 * rows as i32;
                            assert!(h <= room, "{hover:?}: {h} of {room} px @{s}");
                            for l in head.iter().chain(&lines) {
                                assert!(text::measure(l, fpx).0 <= width, "{l} @{s}");
                                assert!(!l.ends_with('…'), "{hover:?} is cut: {l} @{s}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_running_focus_session_shows_its_countdown() {
        let v = ShipView::new(2);
        let m = ShipViewModel {
            focus_label: "Focus 18:42".to_owned(),
            ..model(&[], true)
        };
        assert_eq!(v.info_lines(&m, None).0.as_deref(), Some("Focus 18:42"));
        let aboard = model(&[], true);
        let heading = v.info_lines(&aboard, None).0;
        assert_eq!(heading.as_deref(), Some("Rocky is aboard!"));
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
    fn long_text_is_ellipsized_not_clipped() {
        let fpx = 11.0;
        let long = "Rocky measure everything twice and then measure it again just to be sure";
        let fitted = fit_line(long, fpx, 80);
        assert!(fitted.ends_with('…'));
        assert!(text::measure(&fitted, fpx).0 <= 80);
        assert_eq!(fit_line("Gift", fpx, 80), "Gift");
    }

    #[test]
    fn unlocked_trophies_are_their_pictures_and_locked_ones_dark_shapes() {
        let v = ShipView::new(1);
        let locked = rendered(&v, &model(&[], false), None);
        let open = rendered(&v, &model(&TrophyId::ALL, false), None);
        for (id, at) in TrophyId::ALL.into_iter().zip(PODS_1X) {
            let picture = trophy_picture(id);
            let origin = at - IVec2::new(16, 16);
            for y in 0..TROPHY_1X {
                for x in 0..TROPHY_1X {
                    let p = origin + IVec2::new(x, y);
                    if picture.alpha(x, y) != 0 {
                        assert_eq!(open.pixel(p.x, p.y), picture.pixel(x, y), "{id:?}");
                        assert_eq!(locked.pixel(p.x, p.y), premul(SILHOUETTE), "{id:?}");
                    }
                }
            }
            let rim = premul(SILHOUETTE_RIM);
            let rims = (0..34 * 34)
                .filter(|i| locked.pixel(origin.x - 1 + i % 34, origin.y - 1 + i / 34) == rim)
                .count();
            assert!(rims > 25, "{id:?} reads as a shape: {rims} rim pixels");
        }
    }

    #[test]
    fn hovering_lights_up_only_what_is_hovered() {
        let m = model(&[TrophyId::XenonitePrism], true);
        let v = ShipView::new(2);
        let plain = rendered(&v, &m, None);
        assert_eq!(rendered(&v, &m, Some(ShipHit::TitleBar)), plain);
        let info = v.scaled(INFO_1X);
        for hover in hovers().into_iter().flatten() {
            if hover == ShipHit::TitleBar {
                continue;
            }
            let hot = rendered(&v, &m, Some(hover));
            let mut places = vec![v.hit_rect(hover).unwrap().inflate(10, 10), info];
            if hover == ShipHit::Minimize {
                places.push(v.action_rects()[4]);
            }
            let mut lit = 0;
            for y in 0..hot.h as i32 {
                for x in 0..hot.w as i32 {
                    if hot.pixel(x, y) != plain.pixel(x, y) {
                        let p = IVec2::new(x, y);
                        assert!(places.iter().any(|r| r.contains(p)), "{hover:?} {p:?}");
                        lit += usize::from(!info.contains(p));
                    }
                }
            }
            assert!(lit > 40, "{hover:?} lights {lit} pixels");
        }
    }

    #[test]
    fn rendering_is_deterministic() {
        let m = model(
            &[TrophyId::AstrophageVial, TrophyId::EridianStarChart],
            false,
        );
        let v = ShipView::new(2);
        let a = rendered(&v, &m, Some(ShipHit::GiveGift));
        assert_eq!(a, rendered(&v, &m, Some(ShipHit::GiveGift)));
    }
}
