//! Render a composite preview of everything `rocky_core::gfx` draws over a mock desktop,
//! so the Rust UI can be checked by eye on Linux:
//!
//! ```text
//! cargo run --example render_scene -p rocky-core [-- OUT.png [CROPS_DIR]]
//! ```
//!
//! Writes `/tmp/rocky_rust_scene.png` by default. With `CROPS_DIR`, each element is also
//! written on its own (on a checkerboard, zoomed 2x) for close inspection.

use std::path::{Path, PathBuf};
use std::time::Instant;

use rocky_core::anim::{AnimKey, AnimState, Direction, head_anchor, sprite_rect};
use rocky_core::geom::{IRect, IVec2};
use rocky_core::gfx::bubble::{place_bubble, place_bubble_over, render_bubble};
use rocky_core::gfx::panel::{HitTarget, PanelView};
use rocky_core::gfx::props_view::{render_prop, zipline_point};
use rocky_core::gfx::raster::{Canvas, unpremul};
use rocky_core::gfx::sprites::{Sprites, render_rocky, render_rocky_glow};
use rocky_core::io::{ChipItem, PanelModel, Prop};

const W: u32 = 1600;
const H: u32 = 900;
const TASKBAR: i32 = 48;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args
        .first()
        .map_or_else(|| PathBuf::from("/tmp/rocky_rust_scene.png"), PathBuf::from);
    let crops = args.get(1).map(PathBuf::from);

    let work = IRect::new(0, 0, W as i32, H as i32 - TASKBAR);
    let floor = work.bottom;
    let mut scene = desktop();
    let t = Instant::now();
    let sprites = Sprites::load();
    println!(
        "decoded {} sprite frames in {:.1} ms",
        sprites.total_frames(),
        t.elapsed().as_secs_f64() * 1000.0
    );
    let content: serde_json::Value =
        serde_json::from_str(rocky_core::assets::CONTENT_JSON).expect("content.json");
    let mut parts: Vec<(&str, Canvas)> = Vec::new();

    // 1. Rocky greeting on the floor with his speech bubble.
    let s = 2;
    let foot = IVec2::new(330, floor);
    draw_rocky(
        &mut scene,
        &sprites,
        AnimKey::looping(AnimState::Greeting, Direction::SE),
        3,
        foot,
        s,
        false,
    );
    let bubble = place_bubble(
        "Hello! I am Rocky! You are friend? Fist my bump!",
        s,
        head_anchor(foot, s) - IVec2::new(0, AnimState::Greeting.reach_1x() * s as i32),
        work,
    );
    scene.alpha_over(&bubble.image.canvas, bubble.rect.top_left());
    parts.push(("bubble", bubble.image.canvas.clone()));

    // 2. Rocky thinking, with a question panel (chip 1 hovered).
    let foot = IVec2::new(800, floor);
    draw_rocky(
        &mut scene,
        &sprites,
        AnimKey::looping(AnimState::Thinking, Direction::SE),
        2,
        foot,
        s,
        false,
    );
    let q = &content["questions"][3];
    let model = PanelModel {
        title: q["text"].as_str().unwrap_or("?").to_owned(),
        hint: String::new(),
        chips: q["choices"]
            .as_array()
            .map(|c| {
                c.iter()
                    .map(|v| ChipItem::new(v.as_str().unwrap_or(""), ""))
                    .collect()
            })
            .unwrap_or_default(),
        anchor: head_anchor(foot, s),
    };
    let view = PanelView::layout(&model, s);
    let mut panel = Canvas::default();
    view.render(Some(1), &mut panel);
    let rect = view.screen_rect(model.anchor, work);
    scene.alpha_over(&panel, rect.top_left());
    parts.push(("question_panel", panel));

    // 3. A gift panel with the close button hovered, and a chip being dragged onto a
    //    glowing Rocky.
    let foot = IVec2::new(1130, floor);
    draw_rocky(
        &mut scene,
        &sprites,
        AnimKey::looping(AnimState::Curious, Direction::SE),
        4,
        foot,
        s,
        true,
    );
    let gifts: Vec<ChipItem> = content["gifts"]
        .as_array()
        .map(|g| {
            g.iter()
                .take(5)
                .map(|v| ChipItem::new(v["name"].as_str().unwrap_or(""), ""))
                .collect()
        })
        .unwrap_or_default();
    let gift_model = PanelModel {
        title: "Give Rocky a gift!".into(),
        hint: "Drag a gift onto Rocky".into(),
        chips: gifts,
        anchor: head_anchor(foot, s),
    };
    let gift_view = PanelView::layout(&gift_model, s);
    let mut gift_panel = Canvas::default();
    gift_view.render_target(Some(HitTarget::Close), &mut gift_panel);
    let grect = gift_view.screen_rect(gift_model.anchor, work);
    scene.alpha_over(&gift_panel, grect.top_left());
    parts.push(("gift_panel", gift_panel));
    let ghost = gift_view.render_ghost(0);
    scene.alpha_over(&ghost, IVec2::new(foot.x - 20, floor - 120));
    parts.push(("ghost", ghost));

    // 4. A Xenonite ladder under construction with Rocky climbing it.
    let ladder = Prop::Ladder {
        x: 1480,
        bottom_y: floor,
        top_y: 300,
        progress: 0.72,
    };
    let (lc, lr) = render_prop(&ladder, s);
    scene.alpha_over(&lc, lr.top_left());
    parts.push(("ladder", lc));
    let climber = IVec2::new(1480, floor - 180);
    draw_rocky(
        &mut scene,
        &sprites,
        AnimKey::looping(AnimState::Climb, Direction::NE),
        5,
        climber,
        s,
        false,
    );

    // 5. A zipline being built near the top, Rocky hanging from it with a flipped bubble.
    let (from, to, sag) = (IVec2::new(60, 10), IVec2::new(690, 120), 24.0);
    let zip = Prop::Zipline {
        from,
        to,
        sag,
        progress: 0.62,
    };
    let (zc, zr) = render_prop(&zip, s);
    scene.alpha_over(&zc, zr.top_left());
    parts.push(("zipline", zc));
    let (hx, hy) = zipline_point(from, to, sag, 0.25);
    // Claws on the cable, 64 px (1x) above his feet.
    let hang = IVec2::new(hx as i32, hy as i32 + 128);
    draw_rocky(
        &mut scene,
        &sprites,
        AnimKey::looping(AnimState::Zip, Direction::SE),
        1,
        hang,
        s,
        false,
    );
    let claws = head_anchor(hang, s) - IVec2::new(0, AnimState::Zip.reach_1x() * s as i32);
    let flipped = place_bubble_over(
        "Wheee! Rocky goes zoom on Xenonite line! Amaze amaze amaze!",
        s,
        claws,
        hang.y - claws.y,
        work,
    );
    println!("zipline bubble flipped below Rocky: {}", flipped.tail_up);
    scene.alpha_over(&flipped.image.canvas, flipped.rect.top_left());
    parts.push(("bubble_flipped", flipped.image.canvas.clone()));

    // 6. Rocky at 3x (150 % DPI), and the climbing Rocky talking near the right edge so
    //    his bubble is pushed left and its tail slides right to stay on him.
    let foot3 = IVec2::new(330, 470);
    draw_rocky(
        &mut scene,
        &sprites,
        AnimKey::looping(AnimState::Happy, Direction::SE),
        6,
        foot3,
        3,
        false,
    );
    let edge = place_bubble(
        "Good good good! Up up up!",
        s,
        head_anchor(climber, s) - IVec2::new(0, AnimState::Climb.reach_1x() * s as i32),
        work,
    );
    scene.alpha_over(&edge.image.canvas, edge.rect.top_left());
    parts.push(("bubble_edge", edge.image.canvas.clone()));
    parts.push(("bubble_3x", render_bubble("Question?", 3).canvas));

    save_png(&scene, &out);
    println!("wrote {} ({}x{})", out.display(), scene.w, scene.h);
    if let Some(dir) = crops {
        std::fs::create_dir_all(&dir).expect("create crops dir");
        for (name, part) in parts {
            let path = dir.join(format!("{name}.png"));
            save_png(&on_checkerboard(&part.scaled(2)), &path);
            println!("wrote {}", path.display());
        }
    }
}

fn draw_rocky(
    scene: &mut Canvas,
    sprites: &Sprites,
    key: AnimKey,
    step: u32,
    foot: IVec2,
    scale: u32,
    glow: bool,
) {
    let mut c = Canvas::default();
    if glow {
        render_rocky_glow(sprites.frame(key, step), scale, true, &mut c);
    } else {
        render_rocky(sprites.frame(key, step), scale, &mut c);
    }
    scene.alpha_over(&c, sprite_rect(foot, scale).top_left());
}

/// A mock desktop: a dusky gradient wallpaper, two app windows and a taskbar.
fn desktop() -> Canvas {
    let mut c = Canvas::new(W, H);
    for y in 0..H as i32 {
        let t = y as f32 / H as f32;
        let r = (28.0 + 40.0 * t) as u8;
        let g = (40.0 + 70.0 * t) as u8;
        let b = (78.0 + 60.0 * t) as u8;
        c.fill_rect(IRect::new(0, y, W as i32, y + 1), [r, g, b, 255]);
    }
    for (r, title) in [
        (IRect::new(520, 70, 1010, 400), [70, 110, 190, 255]),
        (IRect::new(1180, 470, 1560, 760), [150, 90, 120, 255]),
    ] {
        c.fill_rect(r, [236, 238, 242, 255]);
        c.fill_rect(IRect::new(r.left, r.top, r.right, r.top + 30), title);
        c.outline_rect(r, [30, 34, 44, 255]);
        for i in 0..6 {
            let y = r.top + 50 + i * 26;
            if y + 10 < r.bottom {
                c.fill_rect(
                    IRect::new(r.left + 20, y, r.right - 60 - i * 20, y + 10),
                    [200, 204, 212, 255],
                );
            }
        }
    }
    let bar = IRect::new(0, H as i32 - TASKBAR, W as i32, H as i32);
    c.fill_rect(bar, [22, 24, 30, 255]);
    for i in 0..6 {
        let x = 620 + i * 60;
        c.rounded_rect(
            IRect::from_xywh(x, bar.top + 8, 40, 32),
            4,
            [70, 76, 92, 255],
            Some([110, 118, 140, 255]),
        );
    }
    c
}

fn on_checkerboard(src: &Canvas) -> Canvas {
    let mut c = Canvas::new(src.w, src.h);
    for y in 0..src.h as i32 {
        for x in 0..src.w as i32 {
            let v = if (x / 8 + y / 8) % 2 == 0 { 70 } else { 110 };
            c.put(x, y, [v, v, v, 255]);
        }
    }
    c.alpha_over(src, IVec2::ZERO);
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
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| unpremul([p[0], p[1], p[2], p[3]]))
        .collect();
    writer.write_image_data(&rgba).expect("PNG data");
}
