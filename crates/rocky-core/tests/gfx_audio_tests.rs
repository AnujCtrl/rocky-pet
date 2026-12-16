//! W3 integration tests: sprites, raster, text, bubble, panel, props and audio, through
//! the public API only (the same surface the Win32 shell uses).

use std::sync::OnceLock;

use rocky_core::anim::{
    AnimKey, AnimState, Direction, FOOT_BOTTOM_PAD_1X, HEAD_TOP_PAD_1X, Sound, TILE_PX,
    ZIP_GRIP_ROW_1X, head_anchor,
};
use rocky_core::assets;
use rocky_core::audio::{self, MAX_VOICES, Mixer, WavError, parse_wav_pcm};
use rocky_core::geom::{IRect, IVec2};
use rocky_core::gfx::bubble::{
    self, BubbleLayout, ROCKY_BODY_SPAN_1X, Tail, place_bubble, place_bubble_over, render_bubble,
};
use rocky_core::gfx::panel::{self, HitTarget, PanelView};
use rocky_core::gfx::props_view::{self, LADDER_W_1X, render_prop, zipline_point};
use rocky_core::gfx::raster::{
    Canvas, Mask, corner_insets, mul255, over, premul, unpremul, with_alpha,
};
use rocky_core::gfx::sprites::{
    self, Frame, SheetLayout, Sprites, decode_png, directional_layout, render_rocky,
    render_rocky_glow, strip_layout,
};
use rocky_core::gfx::text;
use rocky_core::io::{ChipItem, PanelModel, Prop};

// ======================================================================================
// Helpers
// ======================================================================================

fn sprites() -> &'static Sprites {
    static S: OnceLock<Sprites> = OnceLock::new();
    S.get_or_init(Sprites::load)
}

fn content() -> &'static serde_json::Value {
    static C: OnceLock<serde_json::Value> = OnceLock::new();
    C.get_or_init(|| serde_json::from_str(assets::CONTENT_JSON).unwrap())
}

fn questions() -> Vec<(String, Vec<String>)> {
    content()["questions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| {
            let choices = q["choices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c.as_str().unwrap().to_owned())
                .collect();
            (q["text"].as_str().unwrap().to_owned(), choices)
        })
        .collect()
}

fn gift_names() -> Vec<String> {
    content()["gifts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["name"].as_str().unwrap().to_owned())
        .collect()
}

fn quotes() -> Vec<String> {
    content()["quotes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["text"].as_str().unwrap().to_owned())
        .collect()
}

fn model(title: &str, chips: &[&str]) -> PanelModel {
    PanelModel {
        title: title.into(),
        hint: String::new(),
        chips: chips.iter().map(|c| ChipItem::new(*c, "")).collect(),
        anchor: IVec2::new(960, 900),
    }
}

fn model_owned(title: &str, chips: &[String]) -> PanelModel {
    let refs: Vec<&str> = chips.iter().map(String::as_str).collect();
    model(title, &refs)
}

fn encode_png(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(data).unwrap();
    }
    out
}

/// An RGBA image `w` x `h` with `paint(x, y) -> rgba`.
fn rgba_png(w: u32, h: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&paint(x, y));
        }
    }
    encode_png(w, h, png::ColorType::Rgba, &data)
}

/// Sum of the premultiplied blue channel, sum of alpha and count of alpha > 0.
fn frame_stats(frames: &[&Frame]) -> (u64, u64, u64) {
    let (mut b, mut a, mut ink) = (0u64, 0u64, 0u64);
    for f in frames {
        for p in f.px.as_chunks::<4>().0.iter() {
            b += u64::from(p[0]);
            a += u64::from(p[3]);
            ink += u64::from(p[3] != 0);
        }
    }
    (b, a, ink)
}

fn all_frames(state: AnimState) -> Vec<&'static Frame> {
    let s = sprites();
    let dirs: &[Direction] = if state.is_directional() {
        &Direction::ALL
    } else {
        &[Direction::SE]
    };
    let mut out = Vec::new();
    for &d in dirs {
        let key = AnimKey::looping(state, d);
        for step in 0..s.frame_count_dir(state, d) {
            out.push(s.frame(key, step));
        }
    }
    out
}

fn diff_bounds(a: &Canvas, b: &Canvas) -> Option<IRect> {
    assert_eq!((a.w, a.h), (b.w, b.h));
    let mut r: Option<IRect> = None;
    for y in 0..a.h as i32 {
        for x in 0..a.w as i32 {
            if a.pixel(x, y) != b.pixel(x, y) {
                let p = IRect::from_xywh(x, y, 1, 1);
                r = Some(r.map_or(p, |r| r.union(&p)));
            }
        }
    }
    r
}

fn leak(v: Vec<u8>) -> &'static [u8] {
    Box::leak(v.into_boxed_slice())
}

fn pcm(samples: &[i16]) -> &'static [u8] {
    leak(samples.iter().flat_map(|s| s.to_le_bytes()).collect())
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut c = id.to_vec();
    c.extend_from_slice(&(body.len() as u32).to_le_bytes());
    c.extend_from_slice(body);
    if body.len() % 2 == 1 {
        c.push(0);
    }
    c
}

fn fmt_body(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let block = channels * bits / 8;
    let mut f = Vec::new();
    f.extend_from_slice(&tag.to_le_bytes());
    f.extend_from_slice(&channels.to_le_bytes());
    f.extend_from_slice(&rate.to_le_bytes());
    f.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
    f.extend_from_slice(&block.to_le_bytes());
    f.extend_from_slice(&bits.to_le_bytes());
    f
}

fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = chunks.concat();
    let mut v = b"RIFF".to_vec();
    v.extend_from_slice(&(body.len() as u32 + 4).to_le_bytes());
    v.extend_from_slice(b"WAVE");
    v.extend_from_slice(&body);
    v
}

fn simple_wav(samples: &[i16]) -> Vec<u8> {
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    riff(&[
        chunk(b"fmt ", &fmt_body(1, 1, 44_100, 16)),
        chunk(b"data", &data),
    ])
}

fn drain(m: &mut Mixer, block: usize) -> (Vec<i16>, usize) {
    let mut all = Vec::new();
    let mut blocks = 0;
    loop {
        let mut buf = vec![0i16; block];
        let more = m.render(&mut buf);
        blocks += 1;
        all.extend_from_slice(&buf);
        if !more || blocks > 10_000 {
            return (all, blocks);
        }
    }
}

// ======================================================================================
// Sprites: decoding all 12 sheets (178 frames)
// ======================================================================================

#[test]
fn sprites_frame_counts_match_every_sheet() {
    let s = sprites();
    for dir in Direction::ALL {
        assert_eq!(s.frame_count_dir(AnimState::Idle, dir), 8, "idle {dir:?}");
        assert_eq!(s.frame_count_dir(AnimState::Run, dir), 10, "run {dir:?}");
    }
    let strips = [
        (AnimState::Happy, 12),
        (AnimState::Excited, 12),
        (AnimState::Curious, 12),
        (AnimState::Sad, 12),
        (AnimState::Sleep, 12),
        (AnimState::Greeting, 12),
        (AnimState::Thinking, 10),
        (AnimState::Dragged, 8),
        (AnimState::Climb, 8),
        (AnimState::Zip, 8),
    ];
    for (state, n) in strips {
        assert_eq!(s.frame_count(state), n, "{state:?}");
        assert!(s.has_frames(state));
    }
}

#[test]
fn sprites_total_is_178_drawn_frames_and_8_mirrored_ones() {
    let drawn = 4 * 8 + 4 * 10 + 6 * 12 + 10 + 3 * 8;
    assert_eq!(drawn, 178);
    assert_eq!(sprites().total_frames(), drawn + 8, "Zip going left");
}

#[test]
fn sprites_every_frame_is_96px_premultiplied_bgra() {
    for state in AnimState::WITH_SHEET {
        for f in all_frames(state) {
            assert_eq!((f.w, f.h, f.px.len()), (TILE_PX, TILE_PX, 96 * 96 * 4));
            for p in f.px.as_chunks::<4>().0.iter() {
                assert!(
                    p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3],
                    "{state:?}: {p:?} is not premultiplied"
                );
            }
        }
    }
}

#[test]
fn sprites_no_frame_is_blank() {
    for state in AnimState::WITH_SHEET {
        for f in all_frames(state) {
            assert!(!f.is_blank(), "{state:?} has a blank frame");
        }
    }
}

#[test]
fn sprites_golden_sums_match_an_independent_pil_decode() {
    // (ink pixels, sum of premultiplied B, sum of A) per sheet, computed with Pillow from
    // assets/sprites/*.png using round(c * a / 255).
    let golden = [
        (AnimState::Idle, 61_972, 3_341_514, 15_510_876),
        (AnimState::Run, 79_138, 4_339_996, 19_822_284),
        (AnimState::Happy, 27_679, 1_479_409, 6_953_639),
        (AnimState::Excited, 27_094, 1_420_210, 6_806_423),
        (AnimState::Curious, 22_240, 1_199_367, 5_573_847),
        (AnimState::Sad, 23_339, 1_318_043, 5_842_814),
        (AnimState::Sleep, 16_913, 966_331, 4_232_444),
        (AnimState::Greeting, 25_602, 1_325_978, 6_426_853),
        (AnimState::Thinking, 18_920, 976_796, 4_731_280),
        (AnimState::Dragged, 14_653, 817_819, 3_736_515),
        (AnimState::Climb, 16_455, 969_939, 4_196_025),
        (AnimState::Zip, 16_666, 896_680, 4_249_830),
    ];
    assert_eq!(golden.map(|g| g.0), AnimState::WITH_SHEET);
    for (state, ink, sum_b, sum_a) in golden {
        let (b, a, n) = frame_stats(&all_frames(state));
        assert_eq!((n, b, a), (ink, sum_b, sum_a), "{state:?}");
    }
}

#[test]
fn sprites_semi_transparent_pixel_is_premultiplied_exactly() {
    // idle.png NE frame 0, pixel (48, 82) is rgba(32, 22, 20, 76) (checked with Pillow).
    let f = sprites().frame(AnimKey::looping(AnimState::Idle, Direction::NE), 0);
    let i = (82 * 96 + 48) * 4;
    assert_eq!(&f.px[i..i + 4], &[6, 7, 10, 76]);
    let j = (40 * 96 + 48) * 4;
    assert_eq!(&f.px[j..j + 4], &[20, 22, 32, 255]);
}

#[test]
fn sprites_corners_are_transparent_in_every_frame() {
    for state in AnimState::WITH_SHEET {
        for f in all_frames(state) {
            for (x, y) in [(0, 0), (95, 0), (0, 95), (95, 95)] {
                assert_eq!(f.alpha(x, y), 0, "{state:?} corner ({x}, {y})");
            }
        }
    }
}

#[test]
fn sprites_directional_rows_differ_and_strips_ignore_direction() {
    let s = sprites();
    let ne = s.frame(AnimKey::looping(AnimState::Run, Direction::NE), 0);
    let sw = s.frame(AnimKey::looping(AnimState::Run, Direction::SW), 0);
    assert_ne!(ne, sw);
    let a = s.frame(AnimKey::looping(AnimState::Happy, Direction::NE), 3);
    let b = s.frame(AnimKey::looping(AnimState::Happy, Direction::SW), 3);
    assert_eq!(a, b);
}

#[test]
fn sprites_looping_wraps_and_one_shots_hold_the_last_frame() {
    let s = sprites();
    let looping = AnimKey::looping(AnimState::Happy, Direction::SE);
    assert_eq!(s.frame(looping, 12), s.frame(looping, 0));
    assert_eq!(s.frame(looping, 25), s.frame(looping, 1));
    let once = AnimKey::once(AnimState::Happy, Direction::SE);
    assert_eq!(s.frame(once, 11), s.frame(once, 500));
    assert_eq!(s.frame(once, u32::MAX), s.frame(once, 11));
    assert_ne!(s.frame(once, 10), s.frame(once, 11));
}

#[test]
fn sprites_is_finished_only_for_one_shots_after_the_last_frame() {
    let s = sprites();
    let once = AnimKey::once(AnimState::Greeting, Direction::SE);
    assert!(!s.is_finished(once, 10));
    assert!(s.is_finished(once, 11));
    assert!(s.is_finished(once, 99));
    assert!(!s.is_finished(AnimKey::looping(AnimState::Greeting, Direction::SE), 99));
}

#[test]
fn sprites_climb_and_zip_have_their_own_frames_and_fall_borrows_dragged() {
    let s = sprites();
    assert_eq!(s.source_state(AnimState::Climb), AnimState::Climb);
    assert_eq!(s.source_state(AnimState::Zip), AnimState::Zip);
    assert_eq!(s.source_state(AnimState::Fall), AnimState::Dragged);
    let climb = |d| s.frame(AnimKey::looping(AnimState::Climb, d), 4);
    assert_eq!(climb(Direction::NE), climb(Direction::NW));
    assert_ne!(
        climb(Direction::NE),
        s.frame(AnimKey::looping(AnimState::Run, Direction::NE), 4)
    );
    assert_eq!(
        s.frame(AnimKey::looping(AnimState::Fall, Direction::NE), 2),
        s.frame(AnimKey::looping(AnimState::Dragged, Direction::SE), 2)
    );
}

#[test]
fn sprites_zip_is_mirrored_to_the_left_and_grips_the_cable_at_row_19() {
    let s = sprites();
    let zip = |d, i| s.frame(AnimKey::looping(AnimState::Zip, d), i);
    for i in 0..8 {
        let right = zip(Direction::SE, i);
        let left = zip(Direction::SW, i);
        assert_eq!(zip(Direction::NE, i), right);
        assert_eq!(zip(Direction::NW, i), left);
        assert_ne!(left, right, "frame {i} leans into the slope");
        assert_eq!(&left.mirrored(), right);
        for y in 0..96 {
            for x in 0..96 {
                assert_eq!(left.alpha(x, y), right.alpha(95 - x, y));
            }
        }
        // His claws close around the cable, which crosses the middle column at the grip
        // row and falls to the right: the uphill claw is higher than the downhill one.
        for (f, uphill) in [(right, 0..48), (left, 48..96)] {
            let top = |xs: std::ops::Range<i32>| {
                (0..96).find(|&y| xs.clone().any(|x| f.alpha(x, y) != 0))
            };
            let up = top(uphill.clone()).unwrap();
            let down = top(if uphill.start == 0 { 48..96 } else { 0..48 }).unwrap();
            let grip = ZIP_GRIP_ROW_1X;
            assert!(up < down, "frame {i}: {up} above {down}");
            assert!((grip - 12..grip + 6).contains(&up), "frame {i}: {up}");
        }
    }
}

#[test]
fn sprites_stand_on_the_floor_line_and_idle_tops_out_at_the_head_pad() {
    let s = sprites();
    let rows = |f: &Frame| {
        let ink: Vec<i32> = (0..96)
            .filter(|&y| (0..96).any(|x| f.alpha(x, y) != 0))
            .collect();
        (ink[0], *ink.last().unwrap())
    };
    for dir in Direction::ALL {
        for i in 0..8 {
            let (top, bottom) = rows(s.frame(AnimKey::looping(AnimState::Idle, dir), i));
            assert!(
                (HEAD_TOP_PAD_1X..=HEAD_TOP_PAD_1X + 3).contains(&top),
                "{dir:?} {i}: breathing at {top}"
            );
            assert_eq!(bottom, 95 - FOOT_BOTTOM_PAD_1X, "{dir:?} {i}");
        }
    }
}

#[test]
fn sprites_never_reach_higher_than_the_room_a_bubble_leaves() {
    for state in AnimState::WITH_SHEET {
        let highest = all_frames(state)
            .iter()
            .filter_map(|f| (0..96).find(|&y| (0..96).any(|x| f.alpha(x, y) != 0)))
            .min()
            .unwrap();
        let room = HEAD_TOP_PAD_1X - state.reach_1x();
        assert!(highest >= room, "{state:?}: {highest} is above {room}");
        if state.reach_1x() > 0 {
            assert_eq!(highest, room, "{state:?}: the bubble floats");
        }
    }
}

#[test]
fn sprites_climb_claws_reach_the_ladder_rails() {
    // Every frame holds on to both rails: ink on the rail columns well above the feet.
    let s = sprites();
    let rail = props_view::RAIL_OFFSET_1X;
    for i in 0..8 {
        let f = s.frame(AnimKey::looping(AnimState::Climb, Direction::NE), i);
        for x in [48 - rail, 47 + rail] {
            assert!((10..60).any(|y| f.alpha(x, y) != 0), "frame {i} column {x}");
        }
    }
}

#[test]
fn sprites_missing_or_corrupt_sheets_fall_back_to_idle() {
    let garbage = b"\x89PNG\r\n\x1a\nnot really a png".to_vec();
    let s = Sprites::load_with(|state| match state {
        AnimState::Happy => None,
        AnimState::Sad => Some(&garbage[..]),
        other => assets::sprite_bytes(other),
    });
    assert!(!s.has_frames(AnimState::Happy) && !s.has_frames(AnimState::Sad));
    assert_eq!(s.source_state(AnimState::Happy), AnimState::Idle);
    assert_eq!(s.source_state(AnimState::Sad), AnimState::Idle);
    assert_eq!(s.frame_count(AnimState::Sad), 8);
    let key = AnimKey::looping(AnimState::Happy, Direction::NW);
    assert_eq!(
        s.frame(key, 3),
        s.frame(AnimKey::looping(AnimState::Idle, Direction::NW), 3),
        "the Idle fallback keeps the direction"
    );
    assert_eq!(s.total_frames(), 186 - 24);
}

#[test]
fn sprites_with_no_sheets_never_panic() {
    let s = Sprites::load_with(|_| None);
    assert_eq!(s.total_frames(), 0);
    for state in AnimState::ALL {
        for step in [0, 1, u32::MAX] {
            let f = s.frame(AnimKey::once(state, Direction::NE), step);
            assert_eq!((f.w, f.h), (TILE_PX, TILE_PX));
        }
        assert_eq!(s.frame_count(state), 1);
    }
    // Fall's Dragged is missing too, so it falls through to Idle (also missing).
    assert_eq!(s.source_state(AnimState::Fall), AnimState::Idle);
}

#[test]
fn sprites_layouts_cover_strips_grids_and_directional_sheets() {
    assert_eq!(
        directional_layout(960, 384),
        Some(SheetLayout {
            cols: 10,
            rows: 4,
            tile_w: 96,
            tile_h: 96
        })
    );
    assert_eq!(
        directional_layout(50, 384).map(|l| (l.cols, l.tile_w)),
        Some((1, 50))
    );
    assert_eq!(
        strip_layout(768, 96).map(|l| (l.cols, l.rows)),
        Some((8, 1))
    );
    assert_eq!(
        strip_layout(96 * 3, 64).map(|l| (l.cols, l.tile_w)),
        Some((4, 64))
    );
    assert_eq!(
        strip_layout(300, 300).map(|l| (l.cols, l.rows, l.tile_w)),
        Some((3, 3, 100))
    );
    assert_eq!(strip_layout(2, 2), None);
}

#[test]
fn sprites_3x3_grid_sheet_skips_its_blank_cell() {
    // 9 cells of 96 px; the centre cell is empty.
    let grid = rgba_png(288, 288, |x, y| {
        let cell = (y / 96) * 3 + x / 96;
        if cell == 4 || (x % 96) < 20 {
            [0; 4]
        } else {
            [cell as u8 * 20, 100, 50, 255]
        }
    });
    let s = Sprites::load_with(|state| match state {
        AnimState::Excited => Some(&grid[..]),
        other => assets::sprite_bytes(other),
    });
    assert_eq!(s.frame_count(AnimState::Excited), 8);
    let key = AnimKey::looping(AnimState::Excited, Direction::SE);
    // Row-major order with cell 4 skipped: the 5th frame is cell 5.
    let f = s.frame(key, 4);
    assert_eq!(
        unpremul([
            f.px[96 * 4 * 50 + 50 * 4],
            f.px[96 * 4 * 50 + 50 * 4 + 1],
            f.px[96 * 4 * 50 + 50 * 4 + 2],
            255
        ]),
        [100, 100, 50, 255]
    );
}

#[test]
fn sprites_trailing_blank_cells_of_a_directional_sheet_are_dropped() {
    // 5 columns, the last two blank in every row.
    let sheet = rgba_png(480, 384, |x, _| {
        if x / 96 < 3 && x % 96 > 30 && x % 96 < 60 {
            [200, 120, 40, 255]
        } else {
            [0; 4]
        }
    });
    let s = Sprites::load_with(|state| match state {
        AnimState::Idle => Some(&sheet[..]),
        other => assets::sprite_bytes(other),
    });
    for d in Direction::ALL {
        assert_eq!(s.frame_count_dir(AnimState::Idle, d), 3, "{d:?}");
    }
}

#[test]
fn sprites_small_tiles_are_fitted_bottom_centred_with_nearest_scaling() {
    // A strip of four 48 px tiles; each has one opaque pixel at its top-left.
    let strip = rgba_png(192, 48, |x, y| {
        if x % 48 == 0 && y == 0 {
            [255, 0, 0, 255]
        } else {
            [0; 4]
        }
    });
    let s = Sprites::load_with(|state| match state {
        AnimState::Sleep => Some(&strip[..]),
        other => assets::sprite_bytes(other),
    });
    assert_eq!(s.frame_count(AnimState::Sleep), 4);
    let f = s.frame(AnimKey::looping(AnimState::Sleep, Direction::SE), 0);
    assert_eq!((f.w, f.h), (96, 96));
    assert_eq!(f.alpha(0, 0), 255);
    assert_eq!(f.alpha(1, 1), 255, "2x nearest makes a 2x2 block");
    assert_eq!(f.alpha(2, 0), 0);
    assert_eq!(f.alpha(0, 2), 0);
}

#[test]
fn decode_png_handles_every_8bit_colour_type() {
    let gray = encode_png(2, 1, png::ColorType::Grayscale, &[10, 200]);
    assert_eq!(
        decode_png(&gray).unwrap().px,
        vec![10, 10, 10, 255, 200, 200, 200, 255]
    );
    let ga = encode_png(1, 1, png::ColorType::GrayscaleAlpha, &[100, 128]);
    assert_eq!(decode_png(&ga).unwrap().px, vec![50, 50, 50, 128]);
    let rgb = encode_png(1, 1, png::ColorType::Rgb, &[1, 2, 3]);
    assert_eq!(decode_png(&rgb).unwrap().px, vec![3, 2, 1, 255]);
    let rgba = encode_png(1, 1, png::ColorType::Rgba, &[255, 128, 0, 0]);
    assert_eq!(
        decode_png(&rgba).unwrap().px,
        vec![0, 0, 0, 0],
        "alpha 0 is all zero"
    );
    assert!(decode_png(b"nope").is_err());
}

// ======================================================================================
// render_rocky: integer nearest blit and click-through
// ======================================================================================

#[test]
fn render_rocky_sizes_are_exact_multiples() {
    let f = sprites().frame(AnimKey::default(), 0);
    let mut c = Canvas::default();
    for (scale, px) in [(0, 96), (1, 96), (2, 192), (3, 288), (4, 384)] {
        render_rocky(f, scale, &mut c);
        assert_eq!((c.w, c.h, c.px.len()), (px, px, (px * px * 4) as usize));
    }
}

#[test]
fn render_rocky_is_exact_nearest_neighbour_at_2x_and_3x() {
    let f = sprites().frame(AnimKey::looping(AnimState::Excited, Direction::SE), 5);
    let src = f.to_canvas();
    let mut c = Canvas::default();
    for scale in [2u32, 3] {
        render_rocky(f, scale, &mut c);
        for y in 0..c.h as i32 {
            for x in 0..c.w as i32 {
                let s = scale as i32;
                assert_eq!(
                    c.pixel(x, y),
                    src.pixel(x / s, y / s),
                    "{scale}x at ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn render_rocky_keeps_alpha_zero_exactly_for_click_through() {
    let mut c = Canvas::default();
    for state in AnimState::WITH_SHEET {
        for f in all_frames(state) {
            render_rocky(f, 2, &mut c);
            let src = f.to_canvas();
            for y in (0..192).step_by(3) {
                for x in (0..192).step_by(3) {
                    if src.alpha(x / 2, y / 2) == 0 {
                        assert_eq!(c.pixel(x, y), [0; 4]);
                    }
                }
            }
            for (x, y) in [(0, 0), (191, 0), (0, 191), (191, 191)] {
                assert_eq!(c.alpha(x, y), 0, "{state:?}");
            }
        }
    }
}

#[test]
fn render_rocky_reuses_the_destination_between_scales() {
    let f = sprites().frame(AnimKey::default(), 2);
    let mut c = Canvas::new(1000, 1000);
    c.fill_rect(c.rect(), [255, 0, 0, 255]);
    render_rocky(f, 3, &mut c);
    let mut fresh = Canvas::default();
    render_rocky(f, 3, &mut fresh);
    assert_eq!(c, fresh, "stale pixels never survive a reset");
}

#[test]
fn render_rocky_glow_off_is_identical_to_render_rocky() {
    let f = sprites().frame(AnimKey::looping(AnimState::Curious, Direction::SE), 1);
    let (mut a, mut b) = (Canvas::default(), Canvas::default());
    render_rocky(f, 2, &mut a);
    render_rocky_glow(f, 2, false, &mut b);
    assert_eq!(a, b);
}

#[test]
fn render_rocky_glow_adds_a_golden_ring_only_outside_rocky() {
    let f = sprites().frame(AnimKey::looping(AnimState::Curious, Direction::SE), 1);
    let (mut plain, mut glow) = (Canvas::default(), Canvas::default());
    render_rocky(f, 3, &mut plain);
    render_rocky_glow(f, 3, true, &mut glow);
    let mut ring = 0;
    for y in 0..plain.h as i32 {
        for x in 0..plain.w as i32 {
            let (p, g) = (plain.pixel(x, y), glow.pixel(x, y));
            if p[3] != 0 {
                assert_eq!(p, g, "Rocky's own pixels are untouched");
            } else if g != p {
                ring += 1;
                let rgba = unpremul(g);
                assert!(
                    rgba[0] > 200 && rgba[1] > 150 && rgba[2] < 120,
                    "warm gold, got {rgba:?}"
                );
                assert!(g == premul(sprites::GLOW_INNER) || g == premul(sprites::GLOW_OUTER));
            }
        }
    }
    assert!(ring > 500, "a visible ring ({ring} px)");
    assert_eq!(glow.alpha(0, 0), 0, "corners stay click-through");
}

#[test]
fn render_rocky_glow_ring_hugs_the_silhouette() {
    let f = sprites().frame(AnimKey::looping(AnimState::Sad, Direction::SE), 0);
    let mut glow = Canvas::default();
    render_rocky_glow(f, 1, true, &mut glow);
    for y in 0..96 {
        for x in 0..96 {
            if f.alpha(x, y) == 0 && glow.alpha(x, y) != 0 {
                let near = (-2..=2).any(|dy| (-2..=2).any(|dx| f.alpha(x + dx, y + dy) >= 96));
                assert!(near, "glow pixel ({x}, {y}) is more than 2 px from Rocky");
            }
        }
    }
}

// ======================================================================================
// Raster primitives
// ======================================================================================

#[test]
fn raster_premultiply_and_unpremultiply() {
    assert_eq!(premul([200, 100, 50, 0]), [0; 4]);
    assert_eq!(premul([200, 100, 50, 255]), [50, 100, 200, 255]);
    assert_eq!(premul([255, 0, 0, 51]), [0, 0, 51, 51]);
    assert_eq!(unpremul([0, 0, 51, 51]), [255, 0, 0, 51]);
    assert_eq!(unpremul([0; 4]), [0; 4]);
    assert_eq!(with_alpha([1, 2, 3, 255], 128), [1, 2, 3, 128]);
    assert_eq!(mul255(255, 255), 255);
    assert_eq!(mul255(0, 255), 0);
}

#[test]
fn raster_over_compositing() {
    let dst = premul([0, 0, 255, 255]);
    assert_eq!(
        over(dst, premul([255, 0, 0, 255])),
        premul([255, 0, 0, 255])
    );
    assert_eq!(over(dst, [0; 4]), dst);
    let half = over(dst, premul([255, 0, 0, 128]));
    assert_eq!(half[3], 255);
    assert!((i32::from(half[2]) - 128).abs() <= 1 && (i32::from(half[0]) - 127).abs() <= 1);
    assert_eq!(
        over([0; 4], premul([10, 20, 30, 40])),
        premul([10, 20, 30, 40])
    );
}

#[test]
fn raster_fill_rect_clips_and_never_panics() {
    let mut c = Canvas::new(10, 10);
    c.fill_rect(IRect::new(-5, -5, 3, 3), [255, 255, 255, 255]);
    assert_eq!(c.count_ink(), 9);
    c.fill_rect(IRect::new(8, 8, 50, 50), [255, 255, 255, 255]);
    assert_eq!(c.count_ink(), 13);
    c.fill_rect(IRect::new(100, 100, 200, 200), [255, 255, 255, 255]);
    c.fill_rect(IRect::new(5, 5, 2, 2), [255, 255, 255, 255]);
    assert_eq!(c.count_ink(), 13);
    assert_eq!(c.ink_bounds(), Some(IRect::new(0, 0, 10, 10)));
}

#[test]
fn raster_rounded_rect_has_stepped_corners_and_a_traced_border() {
    let mut c = Canvas::new(20, 12);
    let (fill, border) = ([255, 250, 235, 255], [180, 160, 120, 255]);
    c.rounded_rect(c.rect(), 3, fill, Some(border));
    assert_eq!(corner_insets(3), vec![3, 1, 1]);
    // Row 0 starts 3 px in; rows 1-2 start 1 px in.
    assert_eq!(c.alpha(2, 0), 0);
    assert_eq!(c.pixel(3, 0), premul(border));
    assert_eq!(c.alpha(0, 1), 0);
    assert_eq!(c.pixel(1, 1), premul(border));
    assert_eq!(c.pixel(0, 3), premul(border));
    assert_eq!(c.pixel(10, 6), premul(fill));
    assert_eq!(c.alpha(19, 11), 0);
    assert_eq!(c.pixel(16, 11), premul(border));
}

#[test]
fn raster_outline_rect_and_lines() {
    let mut c = Canvas::new(8, 6);
    c.outline_rect(c.rect(), [0, 0, 0, 255]);
    assert_eq!(c.count_ink(), 2 * 8 + 2 * 4);
    assert_eq!(c.alpha(3, 3), 0);
    let mut d = Canvas::new(8, 8);
    d.draw_line(IVec2::new(0, 0), IVec2::new(7, 7), [255, 255, 255, 255]);
    assert_eq!(d.count_ink(), 8);
    assert!((0..8).all(|i| d.alpha(i, i) == 255));
    d.draw_line(IVec2::new(-10, 3), IVec2::new(20, 3), [255, 255, 255, 255]);
    assert_eq!(d.alpha(0, 3), 255);
    assert_eq!(d.alpha(7, 3), 255);
}

#[test]
fn raster_alpha_over_and_blit_scaled() {
    let mut src = Canvas::new(2, 2);
    src.put(0, 0, premul([255, 0, 0, 255]));
    src.put(1, 1, premul([0, 255, 0, 128]));
    let mut dst = Canvas::new(5, 5);
    dst.alpha_over(&src, IVec2::new(-1, -1));
    assert_eq!(dst.pixel(0, 0), premul([0, 255, 0, 128]));
    assert_eq!(dst.count_ink(), 1);
    let mut big = Canvas::new(6, 6);
    big.blit_scaled(&src, IVec2::ZERO, 3);
    assert_eq!(big, src.scaled(3));
    assert_eq!(big.pixel(2, 2), premul([255, 0, 0, 255]));
    assert_eq!(big.pixel(3, 3), premul([0, 255, 0, 128]));
    let mut clipped = Canvas::new(4, 4);
    clipped.blit_scaled(&src, IVec2::new(3, 3), 2);
    assert_eq!(clipped.pixel(3, 3), premul([255, 0, 0, 255]));
}

#[test]
fn raster_fade_scales_all_premultiplied_channels() {
    let mut c = Canvas::new(1, 1);
    c.put(0, 0, [100, 50, 200, 200]);
    c.fade(128);
    assert_eq!(c.pixel(0, 0), [50, 25, 100, 100]);
    c.fade(255);
    assert_eq!(c.pixel(0, 0), [50, 25, 100, 100]);
    c.fade(0);
    assert_eq!(c.pixel(0, 0), [0; 4]);
}

#[test]
fn raster_mask_union_outline_has_no_seam() {
    // Two touching rects: the outline of the union never runs along their join.
    let mut m = Mask::new(20, 20);
    m.fill_rect(IRect::new(2, 2, 18, 10));
    m.fill_rect(IRect::new(6, 10, 14, 16));
    let edge = m.outline();
    // Columns 6 and 13 are the lower rect's own sides; everything between is the join.
    for x in 7..13 {
        assert!(!edge.get(x, 9), "seam at ({x}, 9)");
        assert!(!edge.get(x, 10), "seam at ({x}, 10)");
    }
    assert!(edge.get(2, 5) && edge.get(17, 5) && edge.get(6, 15));
    let grown = m.dilate();
    assert!(grown.get(1, 1) && grown.get(18, 10) && !grown.get(0, 0));
    assert_eq!(m.shifted(IVec2::new(100, 0)).count(), 0);
}

// ======================================================================================
// Text
// ======================================================================================

#[test]
fn text_measure_basics() {
    let (w0, h0) = text::measure("", 15.0);
    assert_eq!(w0, 0);
    assert_eq!(h0, text::line_height(15.0));
    let (w1, h1) = text::measure("Rocky", 15.0);
    let (w2, _) = text::measure("Rocky is a friend", 15.0);
    assert!(w1 > 30 && w2 > w1 && h1 >= 15);
    let (w3, h3) = text::measure("Rocky\nis a friend", 15.0);
    assert_eq!(h3, 2 * text::line_height(15.0));
    assert_eq!(w3, text::measure("is a friend", 15.0).0);
}

#[test]
fn text_measure_scales_with_pixel_size() {
    let s = "Fist my bump!";
    let w1 = text::measure(s, 7.5).0 as f32;
    let w2 = text::measure(s, 15.0).0 as f32;
    let w3 = text::measure(s, 22.5).0 as f32;
    assert!((w2 / w1 - 2.0).abs() < 0.2, "{w1} -> {w2}");
    assert!((w3 / w1 - 3.0).abs() < 0.3, "{w1} -> {w3}");
    assert!(text::line_height(30.0) > text::line_height(15.0));
    assert!(text::baseline(15.0) > 0 && text::baseline(15.0) < text::line_height(15.0) as i32);
}

#[test]
fn text_wrap_respects_max_width_for_all_content() {
    let mut all: Vec<String> = quotes();
    all.extend(questions().into_iter().map(|q| q.0));
    for px in [7.5f32, 15.0, 22.5] {
        let max = (128.0 * px / 7.5) as u32;
        for s in &all {
            for line in text::wrap(s, px, max) {
                assert!(text::measure(&line, px).0 <= max, "{line:?} at {px}px");
            }
        }
    }
}

#[test]
fn text_wrap_keeps_every_word_in_order() {
    for q in quotes() {
        let lines = text::wrap(&q, 15.0, 200);
        let rejoined = lines.join(" ");
        let words: Vec<&str> = q.split_whitespace().collect();
        assert_eq!(
            rejoined.split_whitespace().collect::<Vec<_>>(),
            words,
            "{q}"
        );
    }
}

#[test]
fn text_wrap_honours_explicit_newlines_and_blank_lines() {
    assert_eq!(text::wrap("One\nTwo", 15.0, 1000), vec!["One", "Two"]);
    assert_eq!(text::wrap("A\n\nB", 15.0, 1000), vec!["A", "", "B"]);
    assert_eq!(text::wrap("", 15.0, 100), vec![""]);
    assert_eq!(
        text::wrap("  spaced    out  ", 15.0, 1000),
        vec!["spaced out"]
    );
}

#[test]
fn text_wrap_breaks_a_word_longer_than_the_line() {
    let word = "Eridianengineeringisamazing";
    let max = text::measure("Eridian", 15.0).0;
    let lines = text::wrap(word, 15.0, max);
    assert!(lines.len() >= 3);
    assert_eq!(lines.concat(), word);
    assert!(lines.iter().all(|l| text::measure(l, 15.0).0 <= max));
}

#[test]
fn text_draws_inside_its_measured_box() {
    for s in ["Amaze!", "jumpy Quiz", "Wheee!", "(fist) [bump]", "ÉÀ ÿ"] {
        let (w, h) = text::measure(s, 18.0);
        let mut c = Canvas::new(w + 40, h + 40);
        text::draw_text(&mut c, s, 20, 20, 18.0, [0, 0, 0, 255]);
        let ink = c.ink_bounds().expect("something is drawn");
        let boxed = IRect::from_xywh(20, 20, w as i32, h as i32);
        assert!(
            boxed.contains_rect(&ink),
            "{s:?}: ink {ink:?} outside {boxed:?}"
        );
    }
}

#[test]
fn text_is_drawn_in_the_requested_colour() {
    let mut c = Canvas::new(200, 40);
    text::draw_text(&mut c, "Rocky", 4, 4, 24.0, [0x3C, 0x32, 0x1E, 0xFF]);
    let solid =
        c.px.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] == 255)
            .count();
    assert!(solid > 20, "crisp glyph cores are fully covered");
    for p in c.px.as_chunks::<4>().0.iter().filter(|p| p[3] == 255) {
        assert_eq!(unpremul([p[0], p[1], p[2], p[3]]), [0x3C, 0x32, 0x1E, 0xFF]);
    }
    let mut none = Canvas::new(50, 20);
    text::draw_text(&mut none, "Rocky", 0, 0, 12.0, [0, 0, 0, 0]);
    assert_eq!(none.count_ink(), 0);
}

#[test]
fn text_draw_clips_at_the_canvas_edges() {
    let mut c = Canvas::new(30, 10);
    text::draw_text(&mut c, "Rocky the engineer", -15, -8, 20.0, [0, 0, 0, 255]);
    text::draw_text(&mut c, "Rocky", 25, 5, 20.0, [0, 0, 0, 255]);
    text::draw_text(&mut c, "Two\nlines", 0, 0, 9.0, [0, 0, 0, 255]);
    assert!(c.count_ink() > 0);
}

// ======================================================================================
// Speech bubble
// ======================================================================================

#[test]
fn bubble_sizes_are_scaled_1x_geometry() {
    for scale in 1..=4u32 {
        let b = render_bubble("Hello friend!", scale);
        assert_eq!(b.canvas.w % scale, 0);
        assert_eq!(b.canvas.h % scale, 0);
        let l = BubbleLayout::new("Hello friend!", scale);
        assert_eq!(b.canvas.size(), l.canvas_size());
        assert!(l.body_w >= 30 && l.body_h >= 16);
    }
    assert_eq!(
        render_bubble("x", 0),
        render_bubble("x", 1),
        "scale 0 acts as 1"
    );
}

#[test]
fn bubble_tail_tip_is_the_lowest_opaque_pixel() {
    let b = render_bubble("Amaze amaze!", 2);
    let tip = b.tail_tip;
    assert_eq!(b.canvas.pixel(tip.x, tip.y), premul(bubble::BORDER));
    let ink = b.canvas.ink_bounds().unwrap();
    // Only the 1x shadow pixel lies below the tip.
    assert_eq!(ink.bottom, tip.y + 1 + 2);
    for y in tip.y + 1..b.canvas.h as i32 {
        for x in 0..b.canvas.w as i32 {
            let a = b.canvas.alpha(x, y);
            assert!(
                a == 0 || a == bubble::SHADOW[3],
                "only shadow below the tip"
            );
        }
    }
}

#[test]
fn bubble_border_is_seamless_across_the_tail_base() {
    for scale in [1u32, 2, 3] {
        let l = BubbleLayout::new("Fist my bump!", scale);
        let s = scale as i32;
        let b = render_bubble("Fist my bump!", scale);
        let row = (l.body_h - 1) * s; // the body's bottom border row
        let tip_x = b.tail_tip.x;
        for dx in -3..=3 {
            assert_eq!(
                b.canvas.pixel(tip_x + dx * s, row),
                premul(bubble::FILL),
                "{scale}x: no border across the tail base at dx={dx}"
            );
        }
        // The bottom border runs elsewhere, and the tail's own sides are bordered.
        assert_eq!(b.canvas.pixel(6 * s, row), premul(bubble::BORDER));
        assert_eq!(
            b.canvas.pixel(tip_x - 5 * s, l.body_h * s),
            premul(bubble::BORDER)
        );
        assert_eq!(b.canvas.pixel(tip_x, l.body_h * s), premul(bubble::FILL));
    }
}

#[test]
fn bubble_corners_are_click_through_and_shadow_is_bottom_right() {
    let b = render_bubble("Good good good!", 2);
    let (w, h) = (b.canvas.w as i32, b.canvas.h as i32);
    assert_eq!(b.canvas.alpha(0, 0), 0);
    assert_eq!(b.canvas.alpha(w - 1, 0), 0);
    assert_eq!(b.canvas.alpha(0, h - 1), 0);
    assert_eq!(b.canvas.alpha(w - 1, h - 1), 0);
    let shadow = premul(bubble::SHADOW);
    let shadow_px = b
        .canvas
        .px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| **p == shadow)
        .count();
    assert!(shadow_px > 0);
    assert_eq!(
        b.canvas.pixel(w - 1, 20),
        shadow,
        "right edge column is shadow"
    );
}

#[test]
fn bubble_text_stays_inside_the_border_with_padding() {
    for q in quotes() {
        let l = BubbleLayout::new(&q, 2);
        let b = render_bubble(&q, 2);
        let inner = IRect::new(2 * 2, 2 * 2, (l.body_w - 2) * 2, (l.body_h - 2) * 2);
        for y in 0..b.canvas.h as i32 {
            for x in 0..b.canvas.w as i32 {
                let p = b.canvas.pixel(x, y);
                let rgba = unpremul(p);
                if p[3] >= 0xF0 && rgba[0] < 0x90 {
                    assert!(
                        inner.contains(IVec2::new(x, y)),
                        "{q:?}: text at ({x}, {y})"
                    );
                }
            }
        }
    }
}

#[test]
fn bubble_wraps_long_text_and_honours_newlines() {
    let long =
        "Rocky has been thinking about Astrophage and Xenonite and fist bumps all day long, friend";
    let l = BubbleLayout::new(long, 2);
    assert!(l.lines.len() >= 2);
    let max = bubble::MAX_TEXT_W_1X * 2;
    assert!(
        l.lines
            .iter()
            .all(|line| text::measure(line, bubble::FONT_1X * 2.0).0 <= max)
    );
    assert!(l.body_w <= bubble::MAX_TEXT_W_1X as i32 + 14);
    let one = BubbleLayout::new("A B", 2);
    let two = BubbleLayout::new("A\nB", 2);
    assert_eq!(two.lines, vec!["A", "B"]);
    assert!(two.body_h > one.body_h);
    let empty = render_bubble("", 2);
    assert!(empty.canvas.w > 0 && empty.canvas.h > 0);
}

#[test]
fn bubble_screen_rect_puts_the_tip_on_the_anchor() {
    let b = render_bubble("Hello!", 2);
    let work = IRect::new(0, 0, 1920, 1032);
    let anchor = IVec2::new(900, 800);
    let r = b.screen_rect(anchor, work);
    assert_eq!(r.top_left() + b.tail_tip, anchor);
    assert_eq!(r.size(), b.canvas.size());
}

#[test]
fn bubble_screen_rect_stays_inside_the_work_area() {
    let b = render_bubble("Hello there, friend! Rocky is here!", 2);
    let work = IRect::new(-1920, 0, 0, 1032);
    for anchor in [
        IVec2::new(-1915, 500),
        IVec2::new(-3, 500),
        IVec2::new(-900, 5),
        IVec2::new(-900, 2000),
    ] {
        assert!(
            work.contains_rect(&b.screen_rect(anchor, work)),
            "{anchor:?}"
        );
    }
}

#[test]
fn place_bubble_lands_the_tip_exactly_when_there_is_room() {
    let work = IRect::new(0, 0, 1920, 1032);
    let anchor = head_anchor(IVec2::new(700, 1032), 2);
    let p = place_bubble("Hello! I am Rocky!", 2, anchor, work);
    assert!(!p.tail_up);
    assert_eq!(p.rect.top_left() + p.image.tail_tip, anchor);
    assert!(work.contains_rect(&p.rect));
    assert_eq!(p.rect.size(), p.image.canvas.size());
}

#[test]
fn place_bubble_slides_the_tail_along_the_body_at_screen_edges() {
    let work = IRect::new(0, 0, 1920, 1032);
    for x in [12, 40, 1880, 1910] {
        let anchor = IVec2::new(x, 900);
        let p = place_bubble("Rocky is near the edge of the screen!", 2, anchor, work);
        assert!(work.contains_rect(&p.rect), "x={x}");
        let tip = p.rect.top_left() + p.image.tail_tip;
        let l = BubbleLayout::new("Rocky is near the edge of the screen!", 2);
        let (lo, hi) = l.tail_range();
        let centred = p.image.canvas.w as i32 / 2;
        if x < 100 {
            assert!(p.image.tail_tip.x < centred, "tail slides left at x={x}");
        } else {
            assert!(p.image.tail_tip.x > centred, "tail slides right at x={x}");
        }
        // The tip lands on the anchor unless the corner limit stops it.
        let reachable = (lo * 2..=hi * 2 + 1).contains(&(x - p.rect.left));
        if reachable {
            assert_eq!(tip.x, x, "x={x}");
        }
        assert_eq!(tip.y, 900);
    }
}

#[test]
fn place_bubble_flips_below_rocky_near_the_top_of_the_screen() {
    let work = IRect::new(0, 0, 1920, 1032);
    let foot = IVec2::new(600, 110);
    let anchor = head_anchor(foot, 2);
    let p = place_bubble("Wheee! Rocky is up high on the zipline!", 2, anchor, work);
    assert!(p.tail_up);
    assert_eq!(p.image.tail_tip.y, 0, "the tip is the top row");
    let tip = p.rect.top_left() + p.image.tail_tip;
    assert_eq!(tip.x, anchor.x);
    assert_eq!(tip.y, anchor.y + (ROCKY_BODY_SPAN_1X + 2) * 2);
    assert!(tip.y > foot.y, "below Rocky's feet, not over his face");
    assert!(work.contains_rect(&p.rect));
    let tip_px = p.image.canvas.pixel(p.image.tail_tip.x, 0);
    assert_eq!(tip_px, premul(bubble::BORDER));
}

#[test]
fn place_bubble_over_raised_claws_still_flips_below_his_feet() {
    let work = IRect::new(0, 0, 1920, 1032);
    let foot = IVec2::new(600, 180);
    let anchor = head_anchor(foot, 2) - IVec2::new(0, AnimState::Zip.reach_1x() * 2);
    let p = place_bubble_over("Wheee!", 2, anchor, foot.y - anchor.y, work);
    assert!(p.tail_up);
    assert_eq!((p.rect.top_left() + p.image.tail_tip).y, foot.y + 4);
    // Away from the top it is the same as ever.
    let low = IVec2::new(600, 700);
    assert_eq!(
        place_bubble_over("Wheee!", 2, low, 300, work),
        place_bubble("Wheee!", 2, low, work)
    );
}

#[test]
fn place_bubble_always_fits_a_sweep_of_anchors() {
    let work = IRect::new(100, 50, 1380, 770);
    for y in (0..900).step_by(37) {
        for x in (0..1500).step_by(53) {
            let p = place_bubble("Question? Rocky wants to know!", 2, IVec2::new(x, y), work);
            assert!(work.contains_rect(&p.rect), "({x}, {y}) -> {:?}", p.rect);
        }
    }
}

#[test]
fn bubble_tail_render_with_explicit_offsets() {
    let l = BubbleLayout::new("Tail test", 2);
    let (lo, hi) = l.tail_range();
    assert!(lo < hi);
    let left = l.render(Tail {
        x_1x: -50,
        up: false,
    });
    let clamped = l.render(Tail {
        x_1x: lo,
        up: false,
    });
    assert_eq!(left, clamped, "offsets are clamped clear of the corners");
    let up = l.render(Tail { x_1x: hi, up: true });
    assert_eq!(up.tail_tip, IVec2::new(hi * 2 + 1, 0));
    assert_eq!(up.canvas.size(), left.canvas.size());
}

// ======================================================================================
// Question / gift panel
// ======================================================================================

/// Every chip inside the content area, no overlaps, every label line fits inside its
/// chip's padding, every border pixel untouched by text, title clear of the close button.
fn assert_panel_fits(m: &PanelModel, scale: u32) -> PanelView {
    let v = PanelView::layout(m, scale);
    let s = scale as i32;
    let content = v.content_rect();
    let body = v.body_rect();
    assert!(body.width() >= panel::PANEL_MIN_W_1X * s && body.width() <= panel::PANEL_MAX_W_1X * s);
    let mut canvas = Canvas::default();
    v.render(None, &mut canvas);
    assert_eq!(canvas.size(), v.size());
    let chip_px = panel::CHIP_FONT_1X * scale as f32;
    for i in 0..v.chip_count() {
        let r = v.chip_rect(i).unwrap();
        assert!(
            content.contains_rect(&r),
            "chip {i} {r:?} outside {content:?}"
        );
        for j in i + 1..v.chip_count() {
            assert!(
                !r.intersects(&v.chip_rect(j).unwrap()),
                "chips {i} and {j} overlap"
            );
        }
        let inner = r.width() - 2 * (panel::CHIP_PAD_X + panel::CHIP_BORDER) * s;
        for line in v.chip_lines(i).unwrap() {
            assert!(
                text::measure(line, chip_px).0 as i32 <= inner,
                "{line:?} clipped"
            );
        }
        // The chip border is opaque, so any glyph straying onto it would change it.
        let border = premul(panel::BORDER);
        let r1 = panel::CHIP_RADIUS as i32 * s;
        for y in r.top + r1..r.bottom - r1 {
            for x in (r.left..r.left + s).chain(r.right - s..r.right) {
                assert_eq!(
                    canvas.pixel(x, y),
                    border,
                    "chip {i} side border at ({x}, {y})"
                );
            }
        }
        for x in r.left + r1..r.right - r1 {
            for y in (r.top..r.top + s).chain(r.bottom - s..r.bottom) {
                assert_eq!(
                    canvas.pixel(x, y),
                    border,
                    "chip {i} top/bottom border at ({x}, {y})"
                );
            }
        }
    }
    let title_px = panel::TITLE_FONT_1X * scale as f32;
    let title_max = content.width() - panel::CLOSE_SIZE * s;
    for line in v.title_lines() {
        assert!(
            text::measure(line, title_px).0 as i32 <= title_max,
            "title {line:?}"
        );
    }
    assert!(
        !v.close_rect().intersects(&content) || v.title_lines().is_empty() || {
            // The close button may overlap the margin band only, never a chip.
            (0..v.chip_count()).all(|i| !v.close_rect().intersects(&v.chip_rect(i).unwrap()))
        }
    );
    v
}

#[test]
fn panel_every_question_fits_without_clipping() {
    for scale in [1u32, 2, 3] {
        for (title, choices) in questions() {
            assert_panel_fits(&model_owned(&title, &choices), scale);
        }
    }
}

#[test]
fn panel_real_choices_never_need_wrapping() {
    for (title, choices) in questions() {
        let v = PanelView::layout(&model_owned(&title, &choices), 2);
        assert_eq!(v.chip_count(), choices.len());
        for (i, choice) in choices.iter().enumerate() {
            assert_eq!(v.chip_lines(i).unwrap().len(), 1, "{choice:?}");
        }
    }
}

#[test]
fn panel_all_questions_reuse_a_panel_cleanly() {
    // Re-laying out is pure: the same model always gives the same view.
    let qs = questions();
    let mut canvas = Canvas::default();
    for (title, choices) in &qs {
        let m = model_owned(title, choices);
        let a = PanelView::layout(&m, 2);
        a.render(Some(0), &mut canvas);
        assert_eq!(canvas.size(), a.size());
        assert_eq!(PanelView::layout(&m, 2), a);
    }
}

#[test]
fn panel_four_longest_gift_names_fit() {
    let mut names = gift_names();
    names.sort_by_key(|n| std::cmp::Reverse(text::measure(n, 13.0).0));
    let v = assert_panel_fits(&model_owned("Give Rocky a gift!", &names[..4]), 2);
    assert_eq!(v.columns(), 2);
    assert!((0..4).all(|i| v.chip_lines(i).unwrap().len() == 1));
}

#[test]
fn panel_every_four_gift_combination_fits() {
    let names = gift_names();
    let n = names.len();
    assert!(n >= MIN_GIFTS, "content.json has only {n} gifts");
    let mut combos = 0;
    for a in 0..n {
        for b in a + 1..n {
            for c in b + 1..n {
                for d in c + 1..n {
                    let pick = [
                        names[a].clone(),
                        names[b].clone(),
                        names[c].clone(),
                        names[d].clone(),
                    ];
                    let v = PanelView::layout(&model_owned("Give Rocky a gift!", &pick), 2);
                    let content = v.content_rect();
                    for i in 0..4 {
                        assert!(content.contains_rect(&v.chip_rect(i).unwrap()));
                        assert_eq!(v.chip_lines(i).unwrap().len(), 1);
                    }
                    combos += 1;
                }
            }
        }
    }
    // Every unordered 4-pick was laid out exactly once: C(n, 4), not a fixed count, so
    // the test keeps covering the whole catalogue as content.json grows.
    assert_eq!(combos, choose(n, 4));
}

#[test]
fn panel_all_gifts_at_once_fit() {
    let names = gift_names();
    assert!(
        names.len() >= MIN_GIFTS,
        "content.json has only {} gifts",
        names.len()
    );
    let v = assert_panel_fits(&model_owned("Give Rocky a gift!", &names), 2);
    assert_eq!(v.chip_count(), names.len());
}

/// The gift catalogue never shrinks below the original ten (W2 grew it to fifteen).
const MIN_GIFTS: usize = 10;

/// Binomial coefficient C(n, k), computed independently of the nested pick loops.
fn choose(n: usize, k: usize) -> usize {
    if k > n {
        return 0;
    }
    (0..k).fold(1, |acc, i| acc * (n - i) / (i + 1))
}

#[test]
fn choose_matches_known_binomials() {
    assert_eq!(choose(10, 4), 210);
    assert_eq!(choose(15, 4), 1365);
    assert_eq!(choose(3, 4), 0);
    assert_eq!(choose(4, 4), 1);
}

#[test]
fn panel_four_choices_form_a_balanced_two_by_two_grid() {
    let v = PanelView::layout(&model("Q?", &["Five", "Four", "Six", "Eight"]), 2);
    assert_eq!(v.columns(), 2);
    let r: Vec<IRect> = (0..4).map(|i| v.chip_rect(i).unwrap()).collect();
    assert_eq!(r[0].top, r[1].top);
    assert_eq!(r[2].top, r[3].top);
    assert!(r[2].top > r[0].bottom);
    assert_eq!(r[0].left, r[2].left);
    assert_eq!(r[1].left, r[3].left);
    assert!(
        r.iter().all(|x| x.width() == r[0].width()),
        "equal-width cells"
    );
    // Centred: equal space left and right of the grid.
    let body = v.body_rect();
    assert!(((r[0].left - body.left) - (body.right - r[1].right)).abs() <= 2);
}

#[test]
fn panel_two_short_choices_share_one_row() {
    let v = PanelView::layout(&model("Yes or no?", &["Yes", "No"]), 2);
    assert_eq!(v.columns(), 2);
    assert_eq!(v.chip_rect(0).unwrap().top, v.chip_rect(1).unwrap().top);
}

#[test]
fn panel_odd_last_choice_is_centred_on_its_own_row() {
    let v = PanelView::layout(&model("Pick", &["Alpha", "Beta", "Gamma"]), 2);
    let (a, b, c) = (
        v.chip_rect(0).unwrap(),
        v.chip_rect(1).unwrap(),
        v.chip_rect(2).unwrap(),
    );
    assert!(c.top > a.bottom);
    let row_mid = (a.left + b.right) / 2;
    let last_mid = (c.left + c.right) / 2;
    assert!((row_mid - last_mid).abs() <= 1, "{row_mid} vs {last_mid}");
}

#[test]
fn panel_overlong_choice_wraps_instead_of_stretching_the_panel() {
    let long =
        "A truly enormous answer that keeps on going far beyond any reasonable chip width for sure";
    let v = assert_panel_fits(&model("Q?", &["Short", long]), 2);
    assert!(v.body_rect().width() <= panel::PANEL_MAX_W_1X * 2);
    assert_eq!(v.columns(), 1, "one wide chip forces a single column");
    assert!(v.chip_lines(1).unwrap().len() >= 2);
    let one_word = "Supercalifragilisticexpialidociousxenoniteastrophagepetrovaline";
    assert_panel_fits(&model("Q?", &[one_word]), 2);
}

#[test]
fn panel_narrow_content_keeps_the_minimum_width() {
    let v = PanelView::layout(&model("", &["A"]), 2);
    assert_eq!(v.body_rect().width(), panel::PANEL_MIN_W_1X * 2);
    assert!(v.title_lines().is_empty());
    // Without a title the first chip still starts below the close button.
    assert!(v.chip_rect(0).unwrap().top >= v.close_rect().bottom);
}

#[test]
fn panel_hit_testing_chips_and_close() {
    let v = PanelView::layout(&model("Which?", &["One", "Two", "Three", "Four"]), 2);
    for i in 0..4 {
        let r = v.chip_rect(i).unwrap();
        let c = IVec2::new((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        assert_eq!(v.hit(c), Some(i));
        assert_eq!(v.hit_target(c), Some(HitTarget::Chip(i)));
        assert_eq!(
            v.hit(IVec2::new(r.left, r.top)),
            Some(i),
            "top-left is inside"
        );
        assert_ne!(v.hit(IVec2::new(r.right, r.bottom)), Some(i), "half-open");
    }
    assert_eq!(v.hit(IVec2::new(1, 1)), None);
    assert_eq!(v.hit(IVec2::new(-5, 40)), None);
    let close = v.close_rect();
    let mid = IVec2::new(
        (close.left + close.right) / 2,
        (close.top + close.bottom) / 2,
    );
    assert_eq!(v.hit_target(mid), Some(HitTarget::Close));
    assert_eq!(v.hit(mid), None);
    assert_eq!(v.chip_rect(4), None);
}

#[test]
fn panel_hover_redraws_only_the_hovered_chip() {
    let v = PanelView::layout(&model("Which?", &["One", "Two", "Three"]), 2);
    let (mut plain, mut hover) = (Canvas::default(), Canvas::default());
    v.render(None, &mut plain);
    for i in 0..3 {
        v.render(Some(i), &mut hover);
        let d = diff_bounds(&plain, &hover).expect("hover is visible");
        assert!(v.chip_rect(i).unwrap().contains_rect(&d), "chip {i}: {d:?}");
    }
    v.render(Some(99), &mut hover);
    assert_eq!(plain, hover, "an unknown hover index draws nothing special");
    v.render_target(Some(HitTarget::Close), &mut hover);
    let d = diff_bounds(&plain, &hover).unwrap();
    assert!(v.close_rect().contains_rect(&d));
}

#[test]
fn panel_render_is_click_through_outside_the_rounded_body() {
    let v = PanelView::layout(&model("Hello?", &["Yes", "No"]), 2);
    let mut c = Canvas::default();
    v.render(None, &mut c);
    let (w, h) = (c.w as i32, c.h as i32);
    for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
        assert_eq!(c.alpha(x, y), 0, "({x}, {y})");
    }
    let mid = v.body_rect().center().round();
    assert!(c.alpha(mid.x, mid.y) > 200);
}

#[test]
fn panel_ghost_is_a_translucent_chip() {
    let v = PanelView::layout(&model("Gift?", &["Astrophage", "Xenonite"]), 2);
    let g = v.render_ghost(1);
    let r = v.chip_rect(1).unwrap();
    assert_eq!((g.w as i32, g.h as i32), (r.width() + 2, r.height() + 2));
    let max_a = g.px.as_chunks::<4>().0.iter().map(|p| p[3]).max().unwrap();
    assert!(max_a < 255 && max_a > 150, "translucent ({max_a})");
    assert_eq!(g.alpha(0, 0), 0);
    assert_eq!(v.render_ghost(7), Canvas::default());
}

#[test]
fn panel_screen_rect_sits_above_the_anchor_when_there_is_room() {
    let v = PanelView::layout(&model("Q?", &["A", "B"]), 2);
    let work = IRect::new(0, 0, 1920, 1032);
    let anchor = IVec2::new(960, 900);
    let r = v.screen_rect(anchor, work);
    assert_eq!(r.size(), v.size());
    assert!(r.bottom <= anchor.y && r.bottom >= anchor.y - 20);
    assert!((r.left + r.width() / 2 - anchor.x).abs() <= 1);
}

#[test]
fn panel_screen_rect_clamps_at_corners_with_a_margin() {
    let v = PanelView::layout(&model("Q?", &["A", "B"]), 2);
    let work = IRect::new(0, 0, 1920, 1032);
    let m = panel::SCREEN_MARGIN_1X * 2;
    let tl = v.screen_rect(IVec2::new(0, 0), work);
    assert_eq!((tl.left, tl.top >= m), (m, true));
    let br = v.screen_rect(IVec2::new(5000, 5000), work);
    assert_eq!((br.right, br.bottom), (1920 - m, 1032 - m));
    for (x, y) in [(-500, -500), (-1, 500), (960, -9999), (3000, 300)] {
        let r = v.screen_rect(IVec2::new(x, y), work);
        assert!(
            work.inflate(-m, -m).contains_rect(&r),
            "({x}, {y}) -> {r:?}"
        );
    }
}

#[test]
fn panel_screen_rect_goes_below_rocky_near_the_top() {
    let v = PanelView::layout(&model("Q?", &["A", "B", "C", "D"]), 2);
    let work = IRect::new(0, 0, 1920, 1032);
    let anchor = IVec2::new(800, 60);
    let r = v.screen_rect(anchor, work);
    let feet = anchor.y + ROCKY_BODY_SPAN_1X * 2;
    assert!(r.top > feet, "below Rocky, not over him: {r:?}");
}

#[test]
fn panel_screen_rect_on_a_secondary_monitor_and_when_too_big() {
    let v = PanelView::layout(&model("Q?", &["A", "B"]), 2);
    let work = IRect::new(-1280, -200, 0, 824);
    let r = v.screen_rect(IVec2::new(-640, 600), work);
    assert!(work.contains_rect(&r));
    let tiny = IRect::new(100, 100, 200, 150);
    let pinned = v.screen_rect(IVec2::new(150, 120), tiny);
    let m = panel::SCREEN_MARGIN_1X * 2;
    assert_eq!(pinned.top_left(), IVec2::new(100 + m, 100 + m));
}

#[test]
fn panel_scales_with_the_integer_scale() {
    let m = model("Scale me", &["One", "Two"]);
    let v1 = PanelView::layout(&m, 1);
    let v3 = PanelView::layout(&m, 3);
    assert_eq!(v3.scale(), 3);
    assert!(v3.size().x >= 3 * (v1.size().x - 6) && v3.size().x <= 3 * (v1.size().x + 6));
    assert_eq!(v3.size().x % 3, 0);
    assert_eq!(PanelView::layout(&m, 0), v1);
}

#[test]
fn panel_custom_and_default_hints() {
    let mut m = model("Gift?", &["A"]);
    assert_eq!(PanelView::layout(&m, 2).hint_lines(), [panel::DEFAULT_HINT]);
    m.hint = "Drag a gift onto Rocky".into();
    assert_eq!(
        PanelView::layout(&m, 2).hint_lines(),
        ["Drag a gift onto Rocky"]
    );
}

#[test]
fn panel_with_no_chips_still_renders() {
    let v = PanelView::layout(&model("Nothing to pick", &[]), 2);
    assert_eq!(v.chip_count(), 0);
    let mut c = Canvas::default();
    v.render(Some(0), &mut c);
    assert!(c.count_ink() > 0);
    assert_eq!(v.hit(IVec2::new(50, 50)), None);
}

// ======================================================================================
// Xenonite props
// ======================================================================================

fn ladder(progress: f32) -> Prop {
    Prop::Ladder {
        x: 500,
        bottom_y: 1000,
        top_y: 400,
        progress,
    }
}

#[test]
fn prop_ladder_stands_on_the_floor_centred_on_x() {
    let (c, r) = render_prop(&ladder(0.5), 2);
    assert_eq!(r.size(), c.size());
    assert_eq!(r.bottom, 1000);
    assert_eq!(r.left + r.width() / 2, 500);
    assert_eq!(r.width(), LADDER_W_1X * 2);
}

#[test]
fn prop_ladder_grows_with_progress() {
    let mut last = 0;
    for p in [0.0, 0.1, 0.25, 0.5, 0.75, 1.0] {
        let (c, r) = render_prop(&ladder(p), 2);
        assert!(r.height() >= last, "progress {p}");
        assert!(c.count_ink() > 0, "progress {p} draws something");
        last = r.height();
    }
    let (_, full) = render_prop(&ladder(1.0), 2);
    assert!(
        full.top <= 400 && full.top > 400 - 12,
        "reaches top_y: {full:?}"
    );
    assert_eq!(props_view::ladder_rail_h_1x(600, 1.0, 2), 300);
}

#[test]
fn prop_ladder_rungs_stay_put_while_it_grows() {
    let (a, _) = render_prop(&ladder(0.5), 2);
    let (b, _) = render_prop(&ladder(1.0), 2);
    let rows = props_view::ladder_rail_h_1x(600, 0.5, 2) * 2 - 8;
    for k in 0..rows {
        for x in 0..a.w as i32 {
            assert_eq!(
                a.pixel(x, a.h as i32 - 1 - k),
                b.pixel(x, b.h as i32 - 1 - k),
                "row {k} from the floor"
            );
        }
    }
}

#[test]
fn prop_ladder_has_outline_crystal_and_glowing_rungs() {
    let (c, _) = render_prop(&ladder(1.0), 2);
    let has = |rgba: [u8; 4]| c.px.as_chunks::<4>().0.iter().any(|p| *p == premul(rgba));
    assert!(has(props_view::OUTLINE), "dark outline");
    assert!(has(props_view::AMBER), "amber rungs");
    assert!(has(props_view::AMBER_HOT), "hot rung centres");
    assert!(has(props_view::XENONITE), "teal crystal");
    let translucent =
        c.px.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 0 && p[3] < 255)
            .count();
    assert!(translucent > 100, "translucent Xenonite");
    assert_eq!(
        c.alpha(0, c.h as i32 / 2),
        0,
        "click-through beside the rails"
    );
}

#[test]
fn prop_ladder_sparkles_only_while_building() {
    let white = premul([255, 255, 255, 255]);
    let (building, _) = render_prop(&ladder(0.4), 2);
    let (done, _) = render_prop(&ladder(1.0), 2);
    assert!(building.px.as_chunks::<4>().0.contains(&white));
    assert!(!done.px.as_chunks::<4>().0.contains(&white));
}

#[test]
fn prop_ladder_degenerate_inputs_never_panic() {
    for prop in [
        ladder(f32::NAN),
        ladder(-3.0),
        ladder(9.0),
        Prop::Ladder {
            x: 0,
            bottom_y: 100,
            top_y: 500,
            progress: 1.0,
        },
        Prop::Ladder {
            x: 0,
            bottom_y: i32::MAX,
            top_y: i32::MIN,
            progress: 1.0,
        },
    ] {
        let (c, r) = render_prop(&prop, 3);
        assert_eq!(r.size(), c.size());
        assert!(c.w > 0 && c.h > 0 && i64::from(c.h) <= props_view::MAX_SIDE_PX);
    }
    assert_eq!(
        render_prop(&ladder(f32::NAN), 2),
        render_prop(&ladder(0.0), 2)
    );
    assert_eq!(render_prop(&ladder(7.0), 2), render_prop(&ladder(1.0), 2));
}

fn zip(progress: f32) -> Prop {
    Prop::Zipline {
        from: IVec2::new(200, 300),
        to: IVec2::new(1100, 500),
        sag: 60.0,
        progress,
    }
}

#[test]
fn prop_zipline_rect_covers_both_anchors_and_is_stable() {
    let (c, r) = render_prop(&zip(0.4), 2);
    assert_eq!(r.size(), c.size());
    assert!(r.contains(IVec2::new(200, 300)) && r.contains(IVec2::new(1100, 500)));
    for p in [0.0, 0.2, 0.9, 1.0] {
        assert_eq!(
            render_prop(&zip(p), 2).1,
            r,
            "the window does not move while building"
        );
    }
    // Tight: no more than the crystal padding around the span (and the sag).
    assert!(r.width() <= 900 + 2 * 7 * 2 + 4);
    assert!(r.height() <= 200 + 60 + 2 * 7 * 2 + 4);
}

fn opaque_near(c: &Canvas, r: IRect, p: (f32, f32), radius: i32) -> bool {
    let (x, y) = (p.0 as i32 - r.left, p.1 as i32 - r.top);
    (-radius..=radius).any(|dy| (-radius..=radius).any(|dx| c.alpha(x + dx, y + dy) > 0))
}

#[test]
fn prop_zipline_cable_sags_and_grows_from_the_start() {
    let (from, to, sag) = (IVec2::new(200, 300), IVec2::new(1100, 500), 60.0);
    let (full, r) = render_prop(&zip(1.0), 2);
    let mid = zipline_point(from, to, sag, 0.5);
    assert_eq!(mid.1, 400.0 + 60.0);
    assert!(
        opaque_near(&full, r, mid, 3),
        "cable passes through the sagging mid-span"
    );
    assert!(
        !opaque_near(&full, r, (650.0, 400.0), 3),
        "...not the straight chord"
    );
    let (part, r2) = render_prop(&zip(0.3), 2);
    assert!(opaque_near(
        &part,
        r2,
        zipline_point(from, to, sag, 0.15),
        3
    ));
    assert!(
        !opaque_near(&part, r2, zipline_point(from, to, sag, 0.7), 3),
        "not built yet"
    );
}

#[test]
fn prop_zipline_has_hex_crystal_anchors_at_both_ends() {
    for p in [0.0, 0.5, 1.0] {
        let (c, r) = render_prop(&zip(p), 2);
        for end in [(200.0, 300.0), (1100.0, 500.0)] {
            let (x, y) = (end.0 as i32 - r.left, end.1 as i32 - r.top);
            assert!(c.alpha(x, y) > 200, "anchor at {end:?} (progress {p})");
            assert!(
                c.alpha(x + 6, y) > 0 && c.alpha(x - 6, y) > 0,
                "hex is ~9 units wide"
            );
        }
        let has_amber =
            c.px.as_chunks::<4>()
                .0
                .iter()
                .any(|q| *q == premul(props_view::AMBER_HOT));
        assert!(has_amber, "amber crystal heart");
    }
}

#[test]
fn prop_zipline_degenerate_inputs_never_panic() {
    for prop in [
        Prop::Zipline {
            from: IVec2::new(5, 5),
            to: IVec2::new(5, 5),
            sag: 0.0,
            progress: 0.5,
        },
        Prop::Zipline {
            from: IVec2::new(900, 100),
            to: IVec2::new(100, 900),
            sag: -40.0,
            progress: 1.0,
        },
        Prop::Zipline {
            from: IVec2::new(0, 0),
            to: IVec2::new(0, 700),
            sag: f32::NAN,
            progress: f32::NAN,
        },
        Prop::Zipline {
            from: IVec2::new(-30_000, 0),
            to: IVec2::new(30_000, 0),
            sag: f32::INFINITY,
            progress: 2.0,
        },
        Prop::Zipline {
            from: IVec2::new(-30_000, -30_000),
            to: IVec2::new(30_000, 30_000),
            sag: 500.0,
            progress: 1.0,
        },
    ] {
        let (c, r) = render_prop(&prop, 2);
        assert_eq!(r.size(), c.size());
        assert!(c.w > 0 && c.h > 0);
        assert!(i64::from(c.w.max(c.h)) <= props_view::MAX_SIDE_PX);
        assert!(i64::from(c.w) * i64::from(c.h) <= props_view::MAX_AREA_PX);
    }
}

// ======================================================================================
// WAV parsing
// ======================================================================================

#[test]
fn wav_every_embedded_clip_parses_as_mixer_pcm() {
    for sound in Sound::ALL {
        let bytes = assets::sound_bytes(sound);
        let w = parse_wav_pcm(bytes).unwrap_or_else(|e| panic!("{sound:?}: {e}"));
        assert!(w.is_mixer_format(), "{sound:?}");
        assert_eq!(
            (w.sample_rate, w.channels, w.bits_per_sample),
            (44_100, 1, 16)
        );
        assert_eq!(w.data.len(), bytes.len() - 44, "{sound:?}");
        assert_eq!(w.frames(), w.data.len() / 2);
        assert!((50..3000).contains(&w.duration_ms()), "{sound:?}");
    }
}

#[test]
fn wav_data_is_borrowed_not_copied() {
    let bytes = assets::sound_bytes(Sound::Step);
    let w = parse_wav_pcm(bytes).unwrap();
    let start = bytes.as_ptr() as usize;
    let data = w.data.as_ptr() as usize;
    assert_eq!(data - start, 44, "data points into the embedded file");
}

#[test]
fn wav_parses_at_an_odd_alignment() {
    let wav = simple_wav(&[1, -2, 300, i16::MIN, i16::MAX]);
    let mut shifted = vec![0u8];
    shifted.extend_from_slice(&wav);
    let w = parse_wav_pcm(&shifted[1..]).unwrap();
    let samples: Vec<i16> = w
        .data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    assert_eq!(samples, vec![1, -2, 300, i16::MIN, i16::MAX]);
}

#[test]
fn wav_skips_unknown_chunks_honours_padding_and_any_order() {
    let data: Vec<u8> = [5i16, 6, 7].iter().flat_map(|s| s.to_le_bytes()).collect();
    let wav = riff(&[
        chunk(b"LIST", b"odd"), // 3 bytes + 1 pad byte
        chunk(b"data", &data),
        chunk(b"junk", &[1, 2, 3, 4, 5]),
        chunk(b"fmt ", &fmt_body(1, 1, 44_100, 16)),
    ]);
    let w = parse_wav_pcm(&wav).unwrap();
    assert_eq!(w.data, &data[..]);
    assert!(w.is_mixer_format());
}

#[test]
fn wav_accepts_extensible_pcm_and_other_pcm_layouts() {
    let mut ext = fmt_body(0xFFFE, 2, 22_050, 16);
    ext.extend_from_slice(&22u16.to_le_bytes()); // cbSize
    ext.extend_from_slice(&16u16.to_le_bytes()); // valid bits
    ext.extend_from_slice(&3u32.to_le_bytes()); // channel mask
    ext.extend_from_slice(&[
        1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
    ]);
    let wav = riff(&[chunk(b"fmt ", &ext), chunk(b"data", &[0; 8])]);
    let w = parse_wav_pcm(&wav).unwrap();
    assert_eq!((w.channels, w.sample_rate, w.frames()), (2, 22_050, 2));
    assert!(!w.is_mixer_format());
    let eight = riff(&[
        chunk(b"fmt ", &fmt_body(1, 1, 8_000, 8)),
        chunk(b"data", &[128; 10]),
    ]);
    assert_eq!(parse_wav_pcm(&eight).unwrap().frames(), 10);
}

#[test]
fn wav_rejects_malformed_files() {
    let good_fmt = chunk(b"fmt ", &fmt_body(1, 1, 44_100, 16));
    let data = chunk(b"data", &[0; 4]);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", vec![]),
        ("short", b"RIFF".to_vec()),
        ("not riff", {
            let mut v = simple_wav(&[0]);
            v[0] = b'X';
            v
        }),
        ("not wave", {
            let mut v = simple_wav(&[0]);
            v[8..12].copy_from_slice(b"AVI ");
            v
        }),
        ("no fmt", riff(std::slice::from_ref(&data))),
        ("no data", riff(std::slice::from_ref(&good_fmt))),
        (
            "float",
            riff(&[chunk(b"fmt ", &fmt_body(3, 1, 44_100, 32)), data.clone()]),
        ),
        (
            "adpcm",
            riff(&[chunk(b"fmt ", &fmt_body(2, 1, 44_100, 4)), data.clone()]),
        ),
        (
            "zero channels",
            riff(&[chunk(b"fmt ", &fmt_body(1, 0, 44_100, 16)), data.clone()]),
        ),
        (
            "zero rate",
            riff(&[chunk(b"fmt ", &fmt_body(1, 1, 0, 16)), data.clone()]),
        ),
        (
            "12 bit",
            riff(&[chunk(b"fmt ", &fmt_body(1, 1, 44_100, 12)), data.clone()]),
        ),
        (
            "tiny fmt",
            riff(&[chunk(b"fmt ", &[1, 0, 1, 0]), data.clone()]),
        ),
        ("bad block align", {
            let mut f = fmt_body(1, 1, 44_100, 16);
            f[12] = 3;
            riff(&[chunk(b"fmt ", &f), data.clone()])
        }),
        ("truncated fmt", {
            let mut v = riff(std::slice::from_ref(&good_fmt));
            v.truncate(v.len() - 6);
            v
        }),
    ];
    for (name, bytes) in cases {
        let e: WavError = parse_wav_pcm(&bytes).expect_err(name);
        assert!(e.to_string().starts_with("bad WAV: "), "{name}: {e}");
    }
}

#[test]
fn wav_truncated_data_is_cut_at_the_end_and_to_whole_frames() {
    let mut wav = simple_wav(&[1, 2, 3, 4]);
    wav.truncate(wav.len() - 3); // 2.5 samples left
    let w = parse_wav_pcm(&wav).unwrap();
    assert_eq!(w.data.len(), 4, "the half sample is dropped");
    assert_eq!(w.frames(), 2);
    // A streaming file that claims a huge data size.
    let mut stream = simple_wav(&[9, 9]);
    let at = stream.len() - 4 - 4;
    stream[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    stream[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse_wav_pcm(&stream).unwrap().frames(), 2);
}

// ======================================================================================
// Mixer
// ======================================================================================

#[test]
fn mixer_idle_is_silent_and_reports_no_work() {
    let mut m = Mixer::new();
    let mut buf = [123i16; 256];
    assert!(!m.render(&mut buf));
    assert!(buf.iter().all(|&s| s == 0));
    assert_eq!(m.active_voices(), 0);
    assert_eq!(m.master(), 1.0);
    assert!(!m.is_muted());
    assert!(!m.render(&mut []));
}

#[test]
fn mixer_unity_gain_is_bit_exact_passthrough() {
    let samples: Vec<i16> = (0..500)
        .map(|i| ((i * 977) % 65_536 - 32_768) as i16)
        .collect();
    let mut m = Mixer::new();
    m.play_pcm(pcm(&samples), 1.0);
    let mut out = vec![0i16; 500];
    assert!(!m.render(&mut out), "exactly consumed");
    assert_eq!(out, samples);
}

#[test]
fn mixer_gain_and_master_scale_samples() {
    let mut m = Mixer::new();
    m.play_pcm(pcm(&[1000, -1000, 32_767]), 0.5);
    let mut out = [0i16; 3];
    m.render(&mut out);
    assert_eq!(out, [500, -500, 16_383]);
    m.set_master(0.5);
    m.play_pcm(pcm(&[1000, -1000]), 1.0);
    let mut out = [0i16; 2];
    m.render(&mut out);
    assert_eq!(out, [500, -500]);
    m.set_master(0.25);
    m.play_pcm(pcm(&[1000]), 0.5);
    let mut out = [0i16; 1];
    m.render(&mut out);
    assert_eq!(out, [125]);
}

#[test]
fn mixer_overlapping_voices_sum() {
    let mut m = Mixer::new();
    m.play_pcm(pcm(&[100, 200, 300, 400]), 1.0);
    m.play_pcm(pcm(&[10, 20]), 1.0);
    let mut out = [0i16; 4];
    assert!(!m.render(&mut out));
    assert_eq!(out, [110, 220, 300, 400]);
}

#[test]
fn mixer_saturates_instead_of_wrapping() {
    let mut m = Mixer::new();
    for _ in 0..4 {
        m.play_pcm(pcm(&[30_000, -30_000, 20_000]), 1.0);
    }
    let mut out = [0i16; 3];
    m.render(&mut out);
    assert_eq!(out, [i16::MAX, i16::MIN, i16::MAX]);
}

#[test]
fn mixer_drains_to_silence_and_lets_the_thread_sleep() {
    let mut m = Mixer::new();
    m.play_pcm(pcm(&vec![1000i16; 1000]), 1.0);
    let mut buf = [0i16; 256];
    assert!(m.render(&mut buf));
    assert!(m.render(&mut buf));
    assert!(m.render(&mut buf));
    assert!(!m.render(&mut buf), "1000 samples end inside the 4th block");
    assert_eq!(&buf[..232], &[1000i16; 232][..]);
    assert!(
        buf[232..].iter().all(|&s| s == 0),
        "the tail is zero-filled"
    );
    assert_eq!(m.active_voices(), 0);
    assert!(!m.render(&mut buf));
}

#[test]
fn mixer_caps_at_eight_voices_and_steals_the_one_closest_to_its_end() {
    let mut m = Mixer::new();
    let long = pcm(&vec![1i16; 10_000]);
    for _ in 0..MAX_VOICES - 1 {
        m.play_pcm(long, 1.0);
    }
    m.play_pcm(pcm(&[1000i16; 50]), 1.0); // a short claw tap
    assert_eq!(m.active_voices(), MAX_VOICES);
    m.play_pcm(pcm(&vec![10i16; 10_000]), 1.0); // a new chord
    assert_eq!(m.active_voices(), MAX_VOICES);
    let mut out = [0i16; 1];
    m.render(&mut out);
    assert_eq!(
        out[0],
        7 + 10,
        "the tap was replaced, every long voice survives"
    );
}

#[test]
fn mixer_footsteps_never_cut_off_a_chord() {
    let mut m = Mixer::new();
    m.play(Sound::Happy, 1.0);
    let chord_len = parse_wav_pcm(assets::sound_bytes(Sound::Happy))
        .unwrap()
        .frames();
    let mut rendered = 0;
    let mut buf = [0i16; 441];
    for _ in 0..40 {
        m.play(Sound::Step, 0.6);
        m.play(Sound::Step, 0.6);
        m.render(&mut buf);
        rendered += buf.len();
        assert!(m.active_voices() <= MAX_VOICES);
        if rendered < chord_len {
            // The chord voice is the longest-remaining one, so it is never the victim.
            assert!(m.active_voices() >= 1);
        }
    }
    let (tail, _) = drain(&mut m, 441);
    assert!(
        rendered + tail.len() >= chord_len,
        "the chord played to its end"
    );
}

#[test]
fn mixer_every_sound_plays_for_its_full_length() {
    for sound in Sound::ALL {
        let frames = parse_wav_pcm(assets::sound_bytes(sound)).unwrap().frames();
        let mut m = Mixer::new();
        m.play(sound, 0.8);
        assert_eq!(m.active_voices(), 1, "{sound:?}");
        let block = 1024;
        let (_, blocks) = drain(&mut m, block);
        assert_eq!(blocks, frames.div_ceil(block), "{sound:?}");
    }
}

#[test]
fn mixer_master_volume_changes_apply_to_playing_voices() {
    let mut m = Mixer::new();
    m.play_pcm(pcm(&[1000, 1000, 1000, 1000]), 1.0);
    let mut out = [0i16; 2];
    m.render(&mut out);
    assert_eq!(out, [1000, 1000]);
    m.set_master(0.0);
    m.render(&mut out);
    assert_eq!(out, [0, 0], "silenced at once");
    m.play_pcm(pcm(&[1000]), 1.0);
    assert_eq!(m.active_voices(), 0, "no new voices at master 0");
    m.set_master(-2.0);
    assert_eq!(m.master(), 0.0);
}

#[test]
fn mixer_mute_drops_voices_and_ignores_play_until_unmuted() {
    let mut m = Mixer::new();
    m.play(Sound::Excited, 1.0);
    m.set_muted(true);
    assert!(m.is_muted());
    assert_eq!(m.active_voices(), 0);
    m.play(Sound::Happy, 1.0);
    let mut buf = [5i16; 64];
    assert!(!m.render(&mut buf));
    assert!(buf.iter().all(|&s| s == 0));
    m.set_muted(false);
    m.play(Sound::Happy, 1.0);
    assert!(m.render(&mut buf));
    assert!(buf.iter().any(|&s| s != 0));
}

#[test]
fn mixer_sanitises_gain() {
    let mut m = Mixer::new();
    m.play_pcm(pcm(&[1000]), f32::NAN);
    m.play_pcm(pcm(&[1000]), -1.0);
    m.play_pcm(pcm(&[1000]), 0.0);
    assert_eq!(m.active_voices(), 0);
    m.play_pcm(pcm(&[1000]), 5.0);
    let mut out = [0i16; 1];
    m.render(&mut out);
    assert_eq!(out, [1000], "gain above 1 is clamped to unity");
}

#[test]
fn mixer_ignores_empty_and_odd_length_pcm() {
    let mut m = Mixer::new();
    m.play_pcm(&[], 1.0);
    m.play_pcm(&[7], 1.0);
    assert_eq!(m.active_voices(), 0);
    m.play_pcm(leak(vec![0x10, 0x00, 0xFF]), 1.0);
    let mut out = [0i16; 2];
    assert!(!m.render(&mut out));
    assert_eq!(out, [16, 0], "the dangling byte is ignored");
}

#[test]
fn mixer_play_wav_checks_the_format() {
    let mut m = Mixer::new();
    m.play_wav(leak(simple_wav(&[42, 43])), 1.0).unwrap();
    assert_eq!(m.active_voices(), 1);
    let stereo = riff(&[
        chunk(b"fmt ", &fmt_body(1, 2, 44_100, 16)),
        chunk(b"data", &[0; 8]),
    ]);
    assert!(m.play_wav(leak(stereo), 1.0).is_err());
    assert!(m.play_wav(leak(b"garbage".to_vec()), 1.0).is_err());
    let mut out = [0i16; 2];
    m.render(&mut out);
    assert_eq!(out, [42, 43]);
}

#[test]
fn mixer_stop_all_and_clone() {
    let mut m = Mixer::new();
    m.play(Sound::Sleep, 1.0);
    m.play(Sound::Step, 1.0);
    let mut copy = m.clone();
    m.stop_all();
    assert_eq!(m.active_voices(), 0);
    assert_eq!(copy.active_voices(), 2);
    let mut buf = [0i16; 128];
    assert!(copy.render(&mut buf));
    assert_eq!(audio::SAMPLE_RATE, 44_100);
    assert_eq!((audio::CHANNELS, audio::BITS_PER_SAMPLE), (1, 16));
}
