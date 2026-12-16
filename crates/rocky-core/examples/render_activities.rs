//! Play all twelve of Rocky's activities with the real [`Pet`] and body, and render the key
//! moments of each into a contact sheet, so their look and their transitions can be checked
//! by eye on Linux:
//!
//! ```text
//! cargo run --example render_activities -p rocky-core [-- OUT.png [KIND]]
//! ```
//!
//! Writes `/tmp/rocky_activities_rust_preview.png` by default: one row per activity (a film
//! strip of fetching, setting up, performing and packing up), then every carried item. With
//! a KIND (e.g. `shipfishing`) it writes a denser strip of that one only.

use std::path::{Path, PathBuf};

use rocky_core::anim::{AnimKey, sprite_rect};
use rocky_core::geom::{IRect, IVec2, Monitor, Vec2};
use rocky_core::gfx::activity_view::{clip_below, render_activity, render_carried_item};
use rocky_core::gfx::raster::{Canvas, unpremul};
use rocky_core::gfx::ship::ShipView;
use rocky_core::gfx::sprites::{Sprites, render_rocky};
use rocky_core::gfx::{bubble, render_prop, text};
use rocky_core::io::{Input, Output, PersistedState, Prop};
use rocky_core::mind::activities::{
    ActivityKind, ActivityPhase, ActivityProp, ActivityScene, CarriedItem,
};
use rocky_core::pet::Pet;
use rocky_core::settings::Settings;

const SCALE: u32 = 2;
const SCREEN: IRect = IRect::new(0, 0, 1920, 1080);
const TASKBAR: i32 = 48;
/// One picture of the film strip.
const CELL: IVec2 = IVec2::new(400, 300);
const COLUMNS: usize = 6;
/// 2025-12-06 06:26:40 UTC: 10:42 in base six.
const NOW_MS: u64 = 1_765_002_400_000;

/// Everything the shell would have on screen at one moment.
#[derive(Clone)]
struct Shot {
    scene: Option<ActivityScene>,
    phase: ActivityPhase,
    foot: IVec2,
    anim: AnimKey,
    visible: bool,
    bubble: Option<(String, IVec2)>,
    prop: Option<Prop>,
    ship: Option<IRect>,
    at_ms: u32,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().map_or_else(
        || PathBuf::from("/tmp/rocky_activities_rust_preview.png"),
        PathBuf::from,
    );
    let only = args.next().map(|s| s.to_lowercase());
    let sprites = Sprites::load();
    let kinds: Vec<ActivityKind> = ActivityKind::ALL
        .into_iter()
        .filter(|k| {
            only.as_ref()
                .is_none_or(|o| format!("{k:?}").to_lowercase() == *o)
        })
        .collect();
    let mut rows: Vec<Vec<Canvas>> = Vec::new();
    for kind in kinds {
        let film = play(kind);
        let picks = if only.is_some() {
            let n = COLUMNS * 6;
            (0..n).map(|i| i * (film.len() - 1) / (n - 1)).collect()
        } else {
            key_moments(&film)
        };
        for row in picks.chunks(COLUMNS) {
            rows.push(
                row.iter()
                    .map(|&i| picture(kind, &film[i], &sprites))
                    .collect(),
            );
        }
    }
    let shelf = CarriedItem::ALL.len() as i32 * 66 + 20;
    let w = (CELL.x * COLUMNS as i32).max(shelf);
    let h = CELL.y * rows.len() as i32 + 100;
    let mut sheet = Canvas::new(w as u32, h as u32);
    sheet.fill_rect(sheet.rect(), [24, 28, 38, 255]);
    for (y, row) in rows.iter().enumerate() {
        for (x, cell) in row.iter().enumerate() {
            sheet.alpha_over(cell, IVec2::new(CELL.x * x as i32, CELL.y * y as i32));
        }
    }
    let mut icon = Canvas::default();
    for (i, item) in CarriedItem::ALL.into_iter().enumerate() {
        render_carried_item(item, SCALE, &mut icon);
        let mid = IVec2::new(43 + i as i32 * 66, h - 50);
        sheet.alpha_over(
            &icon,
            mid - IVec2::new(icon.w as i32 / 2, icon.h as i32 / 2),
        );
    }
    save_png(&sheet, &out);
    println!("wrote {} ({} x {})", out.display(), sheet.w, sheet.h);
}

/// Where the ship window is parked for `kind`, if it is open at all: half of the activities
/// fetch their things from its cargo bay, the others from a floor hatch.
fn ship_for(kind: ActivityKind) -> Option<IRect> {
    let open = matches!(
        kind,
        ActivityKind::CursorFirstContact
            | ActivityKind::BaseSixClock
            | ActivityKind::ShipFishing
            | ActivityKind::TetheredHullWalk
            | ActivityKind::ValetParking
            | ActivityKind::NightWatch
    );
    let window = IVec2::new(960, 420);
    open.then(|| ShipView::new(SCALE).roof_rect_local().offset(window))
}

/// Play `kind` from start to finish and film every tick of it.
fn play(kind: ActivityKind) -> Vec<Shot> {
    let state = PersistedState {
        first_run: false,
        ..PersistedState::default()
    };
    let settings = Settings {
        interaction_interval_s: 3_600,
        sleep_timeout_s: 3_600,
        hydration_enabled: false,
        ..Settings::default()
    };
    let mut pet = Pet::new(settings, state, 12);
    let mut now = NOW_MS;
    let mut out = Vec::new();
    let monitor = Monitor::with_bottom_taskbar(SCREEN, TASKBAR, 96);
    pet.handle(Input::MonitorsChanged(vec![monitor]), &mut out);
    let mut ship = ship_for(kind);
    if let Some(rect) = ship {
        pet.handle(Input::ShipOpened { rect }, &mut out);
    }
    let mut cursor = match kind {
        ActivityKind::SonarPing => Vec2::new(940.0, 850.0),
        _ => Vec2::new(1_250.0, 860.0),
    };
    let mut shot = Shot {
        scene: None,
        phase: ActivityPhase::Fetching,
        foot: IVec2::ZERO,
        anim: AnimKey::default(),
        visible: false,
        bubble: None,
        prop: None,
        ship,
        at_ms: 0,
    };
    let mut film = Vec::new();
    let mut started = false;
    let mut performing_ms = 0u32;
    for step in 0..6_000u32 {
        // The human's part of the show.
        match (kind, pet.activity().map(|a| a.1)) {
            (ActivityKind::NightWatch, Some(ActivityPhase::Performing))
                if performing_ms > 16_000 =>
            {
                cursor.x += 4.0;
            }
            (ActivityKind::CursorFirstContact, Some(_)) if performing_ms < 6_000 => {
                cursor.x = 1_250.0 + (step as f32 / 25.0).sin() * 90.0;
            }
            (ActivityKind::PrivateLunch, Some(ActivityPhase::Performing))
                if performing_ms > 6_000 =>
            {
                cursor = shot.foot.as_vec2() - Vec2::new(0.0, 90.0);
            }
            (ActivityKind::CrawlspaceInspection, Some(ActivityPhase::Performing))
                if performing_ms == 33 * 60 =>
            {
                let pos = Vec2::new(shot.foot.x as f32 + 260.0, 1_040.0);
                pet.handle(Input::TaskbarKnock { pos }, &mut out);
            }
            _ => {}
        }
        pet.handle(Input::CursorMoved { pos: cursor }, &mut out);
        if step == 20 {
            started = if kind == ActivityKind::ValetParking {
                // Dragged next to another window, a few pixels off.
                let rect = ship.map(|r| r.offset(IVec2::new(-90, 37)));
                ship = rect;
                pet.handle(
                    Input::ShipMoved {
                        rect: rect.unwrap(),
                    },
                    &mut out,
                );
                true
            } else {
                pet.start_activity(kind, &mut out)
            };
            assert!(started, "{kind:?} did not start");
        }
        now += 33;
        pet.handle(
            Input::Tick {
                dt_ms: 33,
                now_ms: now,
            },
            &mut out,
        );
        for o in out.drain(..) {
            match o {
                Output::ShowActivity(scene) => shot.scene = Some(scene),
                Output::HideActivity => shot.scene = None,
                Output::MoveAndRender { pos, anim, visible } => {
                    (shot.foot, shot.anim, shot.visible) = (pos, anim, visible);
                }
                Output::ShowBubble { text, anchor } => shot.bubble = Some((text, anchor)),
                Output::HideBubble => shot.bubble = None,
                Output::ShowProp(prop) => shot.prop = Some(prop),
                Output::HideProp => shot.prop = None,
                _ => {}
            }
        }
        shot.ship = ship;
        shot.at_ms = step * 33;
        if let Some((_, phase)) = pet.activity() {
            shot.phase = phase;
            if phase == ActivityPhase::Performing {
                performing_ms += 33;
            }
            film.push(shot.clone());
        } else if started && !film.is_empty() {
            break;
        }
    }
    film
}

/// The scene shows what the activity is about.
fn is_highlight(scene: &ActivityScene) -> bool {
    scene.props.iter().any(|p| match p {
        ActivityProp::Crawlspace { peek, .. } => peek.is_some_and(|h| h.open > 0.9),
        ActivityProp::Dominoes { dominoes, .. } => dominoes.iter().any(|d| d.tilt > 0.3),
        ActivityProp::GiftCapsule { .. } => true,
        ActivityProp::BowlingPins { pins } => pins.iter().any(|p| p.angle.abs() > 0.2),
        ActivityProp::Sonar { rings, labels, .. } => {
            !labels.is_empty() && rings.iter().any(|r| (60..200).contains(&r.radius))
        }
        ActivityProp::FishingChain { caught, .. } => caught.is_some(),
        ActivityProp::Tether { sparks, .. } => !sparks.is_empty(),
        ActivityProp::NightWatch { sparks, .. } => sparks.iter().any(|s| s.heat > 0.6),
        ActivityProp::ValetWands { .. } | ActivityProp::TapeMeasure { .. } => true,
        _ => false,
    })
}

/// Six telling moments: in and out of the hatch (or cargo bay), and the show in between.
fn key_moments(film: &[Shot]) -> Vec<usize> {
    let of = |phase: ActivityPhase| {
        let first = film.iter().position(|s| s.phase == phase);
        let last = film.iter().rposition(|s| s.phase == phase);
        (first.unwrap_or(0), last.unwrap_or(0))
    };
    let open = |phase: ActivityPhase| {
        let (a, b) = of(phase);
        (a..=b).find(|&i| {
            let scene = film[i].scene.as_ref();
            scene.is_some_and(|s| {
                let crawl = s.kind == ActivityKind::CrawlspaceInspection;
                let busy = s.carried_item.is_some() || crawl;
                s.hatch.is_some_and(|h| h.open > 0.9) && busy
            })
        })
    };
    let part = |phase: ActivityPhase, k: f32| {
        let (a, b) = of(phase);
        a + ((b - a) as f32 * k) as usize
    };
    let best: Vec<usize> = (0..film.len())
        .filter(|&i| film[i].phase == ActivityPhase::Performing)
        .filter(|&i| film[i].scene.as_ref().is_some_and(is_highlight))
        .collect();
    let show = |k: f32| match best.len() {
        0 => part(ActivityPhase::Performing, k),
        n => best[(n as f32 * k) as usize],
    };
    vec![
        open(ActivityPhase::Fetching).map_or(part(ActivityPhase::Fetching, 0.8), |i| i + 9),
        part(ActivityPhase::Setup, 0.6),
        show(0.15),
        show(0.5),
        show(0.9),
        open(ActivityPhase::PackingUp).map_or(part(ActivityPhase::PackingUp, 0.5), |i| i + 5),
    ]
}

/// Compose `shot` like the desktop would: ship, ladder, Rocky, the stage, his bubble.
fn picture(kind: ActivityKind, shot: &Shot, sprites: &Sprites) -> Canvas {
    // Look at Rocky, or at whatever is on stage beside him.
    let stage = shot.scene.as_ref().map(|s| render_activity(s, SCALE));
    let mid_x = match &stage {
        Some((_, r)) if r.width() > 1 && r.width() < CELL.x => {
            (shot.foot.x + r.center().round().x) / 2
        }
        _ => shot.foot.x,
    };
    // Echoes reach far: step back for them.
    let zoom_out = if kind == ActivityKind::SonarPing {
        2
    } else {
        1
    };
    let size = CELL * zoom_out;
    let x = (mid_x - size.x / 2).clamp(SCREEN.left, SCREEN.right - size.x);
    let y = (shot.foot.y - size.y * 3 / 5).clamp(SCREEN.top, SCREEN.bottom - size.y);
    let view = IRect::from_xywh(x, y, size.x, size.y);
    let to_cell = |p: IVec2| p - view.top_left();

    let mut c = Canvas::new(size.x as u32, size.y as u32);
    for row in 0..size.y {
        let t = (y + row) as f32 / SCREEN.height() as f32;
        let tone = [
            (34.0 + 44.0 * t) as u8,
            (46.0 + 62.0 * t) as u8,
            (84.0 + 50.0 * t) as u8,
            255,
        ];
        c.fill_rect(IRect::new(0, row, size.x, row + 1), tone);
    }
    let floor = to_cell(IVec2::new(0, SCREEN.bottom - TASKBAR)).y;
    c.fill_rect(IRect::new(0, floor, size.x, size.y), [28, 31, 39, 255]);
    c.fill_rect(IRect::new(0, floor, size.x, floor + 1), [58, 63, 76, 255]);
    for i in 0..32 {
        let at = to_cell(IVec2::new(640 + i * 56, SCREEN.bottom - TASKBAR + 10));
        if 640 + i * 56 < 1_300 {
            let icon = IRect::from_xywh(at.x, at.y, 28, 28);
            c.rounded_rect(icon, 4, [66, 74, 92, 255], None);
        }
    }
    if let Some(rect) = shot.ship {
        let model = Pet::new(Settings::default(), PersistedState::default(), 1).ship_model();
        let mut hull = Canvas::default();
        let view = ShipView::new(SCALE);
        view.render(&model, None, &mut hull);
        // `rect` is the deck: the window reaches beyond it on every side.
        let window = rect.top_left() - view.roof_rect_local().top_left();
        c.alpha_over(&hull, to_cell(window));
    }
    if let Some(prop) = &shot.prop {
        let (art, at) = render_prop(prop, SCALE);
        c.alpha_over(&art, to_cell(at.top_left()));
    }
    if shot.visible {
        let mut rocky = Canvas::default();
        let step = shot.at_ms * shot.anim.fps / 1000;
        render_rocky(sprites.frame(shot.anim, step), SCALE, &mut rocky);
        let rect = sprite_rect(shot.foot, SCALE);
        let clip = shot.scene.as_ref().and_then(|s| s.rocky_clip_y);
        clip_below(&mut rocky, rect, clip);
        c.alpha_over(&rocky, to_cell(rect.top_left()));
    }
    if let Some((art, at)) = &stage {
        c.alpha_over(art, to_cell(at.top_left()));
    }
    if let Some((text, anchor)) = &shot.bubble {
        let work = IRect::new(
            SCREEN.left,
            SCREEN.top,
            SCREEN.right,
            SCREEN.bottom - TASKBAR,
        );
        let placed = bubble::place_bubble(text, SCALE, *anchor, work);
        c.alpha_over(&placed.image.canvas, to_cell(placed.rect.top_left()));
    }
    let mut c = shrunk(&c, zoom_out);
    let caption = format!(
        "{kind:?} / {:?} {:.1}s",
        shot.phase,
        shot.at_ms as f32 / 1000.0
    );
    c.fill_rect(IRect::new(0, 0, CELL.x, 18), [12, 14, 20, 220]);
    text::draw_text(&mut c, &caption, 6, 2, 12.0, [240, 220, 174, 255]);
    c.outline_rect(c.rect(), [12, 14, 20, 255]);
    c
}

/// `src` at one `by`-th of its size, averaging.
fn shrunk(src: &Canvas, by: i32) -> Canvas {
    let mut dst = Canvas::new(src.w / by as u32, src.h / by as u32);
    for y in 0..dst.h as i32 {
        for x in 0..dst.w as i32 {
            let mut sum = [0u32; 4];
            for i in 0..by * by {
                let p = src.pixel(x * by + i % by, y * by + i / by);
                for (s, v) in sum.iter_mut().zip(p) {
                    *s += u32::from(v);
                }
            }
            dst.put(x, y, sum.map(|s| (s / (by * by) as u32) as u8));
        }
    }
    dst
}

fn save_png(canvas: &Canvas, path: &Path) {
    let file = std::fs::File::create(path).expect("create PNG");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), canvas.w, canvas.h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("PNG header");
    let rgba: Vec<u8> = canvas
        .px
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| unpremul([p[0], p[1], p[2], p[3]]))
        .collect();
    writer.write_image_data(&rgba).expect("PNG data");
}
