//! Render a preview of Rocky's ship *Blip-A* over a mock desktop, so the ship window and
//! the petting sparkles can be checked by eye on Linux:
//!
//! ```text
//! cargo run --example render_ship -p rocky-core [-- OUT.png]
//! ```
//!
//! Writes `/tmp/rocky_ship_preview.png` by default: on the left, the ship with Rocky
//! perched on its roof mid-petting (sparkles) while an unlocked trophy is hovered; on the
//! right, a fresh ship (mostly locked, a locked trophy hovered) with Rocky on the taskbar.
//! A 2x zoom of the left ship is written next to it (`..._zoom.png`).

use std::path::{Path, PathBuf};

use rocky_core::anim::{AnimKey, AnimState, Direction, sprite_rect};
use rocky_core::geom::{IRect, IVec2};
use rocky_core::gfx::raster::{Canvas, unpremul};
use rocky_core::gfx::ship::{ShipHit, ShipView};
use rocky_core::gfx::sprites::{Sprites, render_rocky_fx};
use rocky_core::io::{ShipViewModel, TrophyId};
use rocky_core::mind::bond;

const W: u32 = 1280;
const H: u32 = 760;
const TASKBAR: i32 = 48;
const SCALE: u32 = 2;

fn main() {
    let out = std::env::args().nth(1).map_or_else(
        || PathBuf::from("/tmp/rocky_ship_preview.png"),
        PathBuf::from,
    );
    let sprites = Sprites::load();
    let mut scene = desktop();

    // Left: a well-loved ship, Rocky aboard and glowing from petting.
    let loved = ShipViewModel {
        bond_title: "Lab Partner".to_owned(),
        bond_points: 52,
        next_tier_points: Some(80),
        favorites_found: 2,
        favorites_total: 4,
        best_streak: 3,
        focus_sessions: 1,
        focus_label: "Focus 18:42".to_owned(),
        trophies: bond::trophy_shelf(&[
            TrophyId::AstrophageVial,
            TrophyId::XenonitePrism,
            TrophyId::TapeMeasure,
            TrophyId::HailMaryModel,
        ]),
        rocky_on_ship: true,
    };
    let view = ShipView::layout(&loved, SCALE);
    let mut ship = Canvas::default();
    view.render(
        &loved,
        Some(ShipHit::Trophy(TrophyId::TapeMeasure)),
        &mut ship,
    );
    let at = IVec2::new(70, 250);
    scene.alpha_over(&ship, at);
    let foot = IVec2::new(at.x + view.size().x / 2 + 40, at.y);
    let key = AnimKey::looping(AnimState::Idle, Direction::SE);
    let mut rocky = Canvas::default();
    render_rocky_fx(sprites.frame(key, 0), SCALE, false, 0.85, 420, &mut rocky);
    scene.alpha_over(&rocky, sprite_rect(foot, SCALE).top_left());

    // Right: a brand-new ship (two trophies), a locked one hovered, Rocky on the taskbar.
    let fresh = ShipViewModel {
        bond_title: "Strange Alien".to_owned(),
        bond_points: 6,
        next_tier_points: Some(15),
        favorites_found: 0,
        favorites_total: 4,
        best_streak: 1,
        focus_sessions: 0,
        focus_label: String::new(),
        trophies: bond::trophy_shelf(&[TrophyId::XenonitePrism, TrophyId::EridianStarChart]),
        rocky_on_ship: false,
    };
    let view2 = ShipView::layout(&fresh, SCALE);
    let mut ship2 = Canvas::default();
    view2.render(
        &fresh,
        Some(ShipHit::Trophy(TrophyId::FriendshipBadge)),
        &mut ship2,
    );
    let at2 = IVec2::new(W as i32 - view2.size().x - 70, 120);
    scene.alpha_over(&ship2, at2);
    let floor = IVec2::new(at2.x + 120, H as i32 - TASKBAR);
    let idle = AnimKey::looping(AnimState::Idle, Direction::SW);
    let mut rocky2 = Canvas::default();
    render_rocky_fx(sprites.frame(idle, 0), SCALE, false, 0.0, 0, &mut rocky2);
    scene.alpha_over(&rocky2, sprite_rect(floor, SCALE).top_left());

    save_png(&scene, &out);
    let zoom_path = out.with_file_name(format!(
        "{}_zoom.png",
        out.file_stem().and_then(|s| s.to_str()).unwrap_or("ship")
    ));
    save_png(&ship.scaled(2), &zoom_path);
    println!("wrote {} and {}", out.display(), zoom_path.display());
}

/// A mock desktop: a dusky gradient wallpaper and a taskbar.
fn desktop() -> Canvas {
    let mut c = Canvas::new(W, H);
    for y in 0..H as i32 {
        let t = y as f32 / H as f32;
        let r = (28.0 + 40.0 * t) as u8;
        let g = (40.0 + 70.0 * t) as u8;
        let b = (78.0 + 60.0 * t) as u8;
        c.fill_rect(IRect::new(0, y, W as i32, y + 1), [r, g, b, 255]);
    }
    let bar = IRect::new(0, H as i32 - TASKBAR, W as i32, H as i32);
    c.fill_rect(bar, [22, 24, 30, 255]);
    for i in 0..6 {
        let x = 470 + i * 60;
        c.rounded_rect(
            IRect::new(x, bar.top + 8, x + 40, bar.bottom - 8),
            4,
            [60, 66, 80, 255],
            None,
        );
    }
    c
}

fn save_png(canvas: &Canvas, path: &Path) {
    let file = std::fs::File::create(path).expect("create PNG");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), canvas.w, canvas.h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("PNG header");
    let rgba: Vec<u8> = canvas
        .px
        .chunks_exact(4)
        .flat_map(|p| unpremul([p[0], p[1], p[2], p[3]]))
        .collect();
    writer.write_image_data(&rgba).expect("PNG data");
}
