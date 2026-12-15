//! Integration tests for `rocky_core::body` (W1), through the public `Body` API only.
//!
//! The first block ports `tests/test_engine.py` (engine.py's `PetEngine`) onto `Body`.
//! engine.py's states map onto body commands: ROAMING = `Roam`; ASKING, REACTING,
//! QUOTING, SLEEPING, GREETING, THINKING, INTRO and HIDDEN = `Stop`; DRAGGED =
//! `DragStart` .. `DragEnd`. engine.py's inactivity / sleep timer moved to the mind (W2);
//! its body-side guarantees (a stopped Rocky never drifts or wakes himself up, any later
//! `Roam` resumes him) are ported here. The exact per-tick engine math (bounces, idle
//! counters, random turns, velocity on release) is ported in `body::physics`'s unit tests.
//!
//! Every monitor below is at 96 DPI, so Rocky's sprite scale is 2 and engine.py's 64 px
//! `MARGIN` keeps the foot anchor 64 px inside the work area's sides.

use rocky_core::anim::{AnimKey, AnimState, Direction, TILE_PX, sprite_rect};
use rocky_core::body::{Body, BodyCommand, BodyEvent};
use rocky_core::geom::{IRect, IVec2, Monitor, Vec2};
use rocky_core::io::Prop;

/// 1920x1080 at 100 % with a 48 px bottom taskbar: floor at y = 1032.
fn hd() -> Monitor {
    Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96)
}

/// Same as `hd` but `dx` px to the right and `dy` px down.
fn hd_at(dx: i32, dy: i32) -> Monitor {
    Monitor::with_bottom_taskbar(IRect::from_xywh(dx, dy, 1920, 1080), 48, 96)
}

const FLOOR: f32 = 1032.0;
/// engine.py `MARGIN` at scale 2.
const MARGIN: f32 = 64.0;
const FRAME_MS: u32 = 33;

fn body_on(monitors: &[Monitor]) -> Body {
    let mut b = Body::new(7);
    b.set_monitors(monitors);
    b
}

fn free_body() -> Body {
    let mut b = Body::new(11);
    b.set_free_roam(true);
    b.set_monitors(&[hd()]);
    b
}

/// One shell-like frame: the state after a `step(FRAME_MS)` plus its events.
#[derive(Clone, Debug)]
struct Frame {
    pos: Vec2,
    key: AnimKey,
    mode: AnimState,
    prop: Option<Prop>,
    events: Vec<BodyEvent>,
}

fn trace(b: &mut Body, ms: u32) -> Vec<Frame> {
    let mut frames = Vec::new();
    let mut left = ms;
    while left > 0 {
        let dt = left.min(FRAME_MS);
        left -= dt;
        let mut events = Vec::new();
        b.step(dt, &mut events);
        let (pos, key) = b.pose();
        frames.push(Frame {
            pos,
            key,
            mode: b.mode(),
            prop: b.active_prop(),
            events,
        });
    }
    frames
}

fn run(b: &mut Body, ms: u32) -> Vec<BodyEvent> {
    trace(b, ms).into_iter().flat_map(|f| f.events).collect()
}

/// Step frame by frame until `pred` holds for an event; returns the elapsed ms.
fn run_until_event(b: &mut Body, max_ms: u32, pred: impl Fn(&BodyEvent) -> bool) -> Option<u32> {
    let mut t = 0;
    while t < max_ms {
        let mut events = Vec::new();
        b.step(FRAME_MS, &mut events);
        t += FRAME_MS;
        if events.iter().any(&pred) {
            return Some(t);
        }
    }
    None
}

fn landed(e: &BodyEvent) -> bool {
    matches!(e, BodyEvent::Landed { .. })
}

fn count(events: &[BodyEvent], pred: impl Fn(&BodyEvent) -> bool) -> usize {
    events.iter().filter(|e| pred(e)).count()
}

fn pos(b: &Body) -> Vec2 {
    b.pose().0
}

/// `WalkTo` and wait for `Arrived`.
fn walk_to(b: &mut Body, x: i32) {
    b.command(BodyCommand::WalkTo { x });
    let t = run_until_event(b, 120_000, |e| *e == BodyEvent::Arrived);
    assert!(t.is_some(), "never arrived at {x}");
}

/// Drop Rocky from `foot` (taskbar mode) and wait until he has landed and settled.
fn drop_from(b: &mut Body, foot: Vec2) -> f32 {
    b.command(BodyCommand::Teleport { foot });
    let mut speed = None;
    for _ in 0..300 {
        let mut events = Vec::new();
        b.step(FRAME_MS, &mut events);
        for e in events {
            if let BodyEvent::Landed { speed: s } = e {
                speed.get_or_insert(s);
            }
        }
        if speed.is_some() && b.mode() != AnimState::Fall {
            break;
        }
    }
    speed.expect("never landed")
}

// =====================================================================================
// Ported from tests/test_engine.py
// =====================================================================================

#[test]
fn engine_initial_state_is_roaming() {
    let mut b = body_on(&[hd()]);
    run(&mut b, FRAME_MS);
    assert_eq!(b.mode(), AnimState::Run);
    let (_, key) = b.pose();
    assert_eq!(key.state, AnimState::Run);
    assert_eq!(key.fps, 12, "walk cycle plays at RUN_FPS");
    assert!(key.looping);
}

#[test]
fn engine_set_state_stop_switches_to_idle() {
    let mut b = body_on(&[hd()]);
    run(&mut b, 500);
    b.command(BodyCommand::Stop);
    assert_eq!(b.mode(), AnimState::Idle);
    let (_, key) = b.pose();
    assert_eq!(
        (key.state, key.fps, key.looping),
        (AnimState::Idle, 7, true)
    );
}

#[test]
fn engine_movement_updates_position() {
    let mut b = body_on(&[hd()]);
    let before = pos(&b);
    run(&mut b, FRAME_MS);
    assert_ne!(pos(&b), before);
}

#[test]
fn engine_bounce_off_right_edge() {
    let mut b = body_on(&[hd()]);
    walk_to(&mut b, 5000); // clamped to the walkable edge
    assert_eq!(pos(&b).x, 1920.0 - MARGIN);
    b.command(BodyCommand::Roam);
    let events = run(&mut b, 500);
    assert!(events.contains(&BodyEvent::Turned));
    assert_eq!(b.pose().1.dir, Direction::SW);
    assert!(pos(&b).x < 1920.0 - MARGIN);
}

#[test]
fn engine_bounce_off_left_edge() {
    let mut b = body_on(&[hd()]);
    walk_to(&mut b, -5000);
    assert_eq!(pos(&b).x, MARGIN);
    b.command(BodyCommand::Roam);
    let events = run(&mut b, 500);
    assert!(events.contains(&BodyEvent::Turned));
    assert_eq!(b.pose().1.dir, Direction::SE);
    assert!(pos(&b).x > MARGIN);
}

#[test]
fn engine_bounce_off_top_and_bottom_edges_in_free_roam() {
    // engine.py bounces off all four edges; in Free Roam the vertical extent is the work
    // area (feet never below the floor, head never above the top).
    let mut b = free_body();
    let frames = trace(&mut b, 120_000);
    let ys: Vec<f32> = frames.iter().map(|f| f.pos.y).collect();
    let top = ys.iter().copied().fold(f32::MAX, f32::min);
    let bottom = ys.iter().copied().fold(f32::MIN, f32::max);
    assert!(
        top >= 134.0,
        "head stays inside the work area (foot y {top})"
    );
    assert!(
        bottom <= FLOOR,
        "feet never sink into the taskbar (foot y {bottom})"
    );
    // He went up and came back down at least once: both vertical facings occurred.
    let ups = frames
        .iter()
        .filter(|f| matches!(f.key.dir, Direction::NE | Direction::NW));
    let downs = frames
        .iter()
        .filter(|f| matches!(f.key.dir, Direction::SE | Direction::SW));
    assert!(ups.count() > 0 && downs.count() > 0);
}

#[test]
fn engine_no_movement_when_asking() {
    let mut b = body_on(&[hd()]);
    run(&mut b, 200);
    b.command(BodyCommand::Stop);
    let before = pos(&b);
    run(&mut b, FRAME_MS);
    assert_eq!(pos(&b), before);
}

#[test]
fn engine_no_movement_in_non_roaming_states() {
    // ASKING, REACTING, QUOTING, SLEEPING, GREETING, THINKING, INTRO, HIDDEN all hold
    // Rocky with `Stop`, in both roam modes; DRAGGED holds him in the hand.
    for free in [false, true] {
        let mut b = Body::new(3);
        b.set_free_roam(free);
        b.set_monitors(&[hd()]);
        run(&mut b, 400);
        b.command(BodyCommand::Stop);
        let before = pos(&b);
        let events = run(&mut b, 50 * FRAME_MS);
        assert_eq!(pos(&b), before, "free_roam={free}");
        assert_eq!(b.mode(), AnimState::Idle);
        assert!(events.is_empty(), "a held Rocky emits nothing: {events:?}");
    }
}

#[test]
fn engine_idle_transition() {
    // engine.py pauses (IDLE) after 100-300 roaming ticks and resumes after 40-80.
    let mut b = body_on(&[hd()]);
    let frames = trace(&mut b, 30_000);
    let first_idle = frames.iter().position(|f| f.mode == AnimState::Idle);
    let first_idle = first_idle.expect("Rocky never paused in 30 s");
    let t = first_idle as u32 * FRAME_MS;
    assert!((3_300..=10_100).contains(&t), "first pause after {t} ms");
    let resumed = frames[first_idle..]
        .iter()
        .position(|f| f.mode == AnimState::Run);
    let pause = resumed.expect("never resumed") as u32 * FRAME_MS;
    assert!((1_300..=2_800).contains(&pause), "pause lasted {pause} ms");
}

#[test]
fn engine_expanded_states_exist() {
    // Every locomotion pose the body reports shows up in one scripted session.
    let mut b = body_on(&[hd()]);
    let mut seen = std::collections::BTreeSet::new();
    for f in trace(&mut b, 12_000) {
        seen.insert(f.mode);
    }
    b.command(BodyCommand::DragStart {
        cursor: Vec2::new(960.0, 900.0),
    });
    seen.insert(b.mode());
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(900.0, 500.0),
    });
    b.command(BodyCommand::DragEnd {
        cursor: Vec2::new(900.0, 500.0),
    });
    b.command(BodyCommand::BuildStunt);
    for f in trace(&mut b, 30_000) {
        seen.insert(f.mode);
    }
    for s in [
        AnimState::Idle,
        AnimState::Run,
        AnimState::Dragged,
        AnimState::Fall,
        AnimState::Climb,
        AnimState::Zip,
    ] {
        assert!(seen.contains(&s), "{s:?} never reported (saw {seen:?})");
    }
}

#[test]
fn engine_sleeping_rocky_stops_moving_and_never_wakes_himself() {
    let mut b = body_on(&[hd()]);
    run(&mut b, 300);
    b.command(BodyCommand::Stop); // the mind put him to sleep
    let before = pos(&b);
    run(&mut b, 100 * FRAME_MS);
    assert_eq!(pos(&b), before);
    assert_eq!(b.mode(), AnimState::Idle, "no automatic wake-up");
}

#[test]
fn engine_wake_returns_to_roaming() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    run(&mut b, 1_000);
    b.command(BodyCommand::Roam);
    let before = pos(&b);
    run(&mut b, FRAME_MS);
    assert_eq!(b.mode(), AnimState::Run);
    assert_ne!(pos(&b), before);
}

#[test]
fn engine_non_roaming_states_never_wander_off_or_stunt() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    let events = run(&mut b, 600_000); // ten minutes of "asking"
    assert!(events.is_empty());
    assert_eq!(pos(&b), Vec2::new(960.0, FLOOR));
}

#[test]
fn engine_start_drag_enters_dragged() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::DragStart {
        cursor: pos(&b) - Vec2::new(0.0, 80.0),
    });
    assert_eq!(b.mode(), AnimState::Dragged);
    assert_eq!(b.pose().1.state, AnimState::Dragged);
}

#[test]
fn engine_start_drag_wakes_sleeping_rocky() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    run(&mut b, 1_000);
    b.command(BodyCommand::DragStart { cursor: pos(&b) });
    assert_eq!(b.mode(), AnimState::Dragged);
}

#[test]
fn engine_drag_to_moves() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::DragStart { cursor: pos(&b) });
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(500.0, 300.0),
    });
    assert_eq!(pos(&b), Vec2::new(500.0, 300.0));
}

#[test]
fn engine_drag_keeps_the_grab_point_under_the_cursor() {
    let mut b = body_on(&[hd()]);
    let foot = pos(&b);
    let grab = foot + Vec2::new(10.0, -90.0); // his shell, not his feet
    b.command(BodyCommand::DragStart { cursor: grab });
    assert_eq!(pos(&b), foot, "grabbing does not move him");
    b.command(BodyCommand::DragMove {
        cursor: grab + Vec2::new(-300.0, -200.0),
    });
    assert_eq!(pos(&b), foot + Vec2::new(-300.0, -200.0));
}

#[test]
fn engine_drag_to_clamps_inside_screen() {
    // engine.py clamps his centre MARGIN inside the screen; the foot anchor version keeps
    // the sprite's sides 64 px in, his head inside the top and his feet above the taskbar.
    let cases = [
        ((-500.0, -500.0), (MARGIN, 134.0)),
        ((99_999.0, 99_999.0), (1920.0 - MARGIN, FLOOR)),
        ((0.0, 600.0), (MARGIN, 600.0)),
        ((1000.0, 1080.0), (1000.0, FLOOR)),
    ];
    for ((tx, ty), (ex, ey)) in cases {
        let mut b = body_on(&[hd()]);
        b.command(BodyCommand::DragStart { cursor: pos(&b) });
        b.command(BodyCommand::DragMove {
            cursor: Vec2::new(tx, ty),
        });
        assert_eq!(pos(&b), Vec2::new(ex, ey), "drag to ({tx}, {ty})");
    }
}

#[test]
fn engine_no_tick_movement_while_dragged() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::DragStart { cursor: pos(&b) });
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(400.0, 400.0),
    });
    let events = run(&mut b, 50 * FRAME_MS);
    assert_eq!(pos(&b), Vec2::new(400.0, 400.0));
    assert_eq!(b.mode(), AnimState::Dragged, "never falls out of your hand");
    assert!(events.is_empty());
}

#[test]
fn engine_end_drag_resumes_roaming_on_the_floor() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    b.command(BodyCommand::DragStart { cursor: pos(&b) });
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(700.0, 600.0),
    });
    run(&mut b, 200);
    b.command(BodyCommand::DragEnd {
        cursor: Vec2::new(700.0, 600.0),
    });
    assert_eq!(b.mode(), AnimState::Fall);
    assert!(run_until_event(&mut b, 5_000, landed).is_some());
    let frames = trace(&mut b, 2_000);
    assert!(
        frames.iter().any(|f| f.mode == AnimState::Run),
        "a released Rocky goes back to roaming, even if he was stopped before"
    );
}

#[test]
fn engine_end_drag_resumes_diagonal_roaming_in_free_roam() {
    let mut b = free_body();
    b.command(BodyCommand::Stop);
    b.command(BodyCommand::DragStart { cursor: pos(&b) });
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(800.0, 500.0),
    });
    b.command(BodyCommand::DragEnd {
        cursor: Vec2::new(800.0, 500.0),
    });
    assert_eq!(b.mode(), AnimState::Run, "free roam has no gravity");
    let before = pos(&b);
    run(&mut b, 100);
    let after = pos(&b);
    assert_ne!(after.x, before.x);
    assert_ne!(after.y, before.y, "movement is always diagonal");
}

#[test]
fn engine_end_drag_without_drag_is_ignored() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    let before = pos(&b);
    b.command(BodyCommand::DragEnd {
        cursor: Vec2::new(100.0, 100.0),
    });
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(100.0, 100.0),
    });
    assert_eq!(pos(&b), before);
    assert_eq!(b.mode(), AnimState::Idle);
}

// =====================================================================================
// Taskbar floor walker
// =====================================================================================

#[test]
fn feet_rest_flush_on_the_taskbar_top() {
    let b = body_on(&[hd()]);
    assert_eq!(pos(&b), Vec2::new(960.0, FLOOR));
    assert_eq!(b.scale(), 2);
    // Sprite placement contract: feet 13 px (x2) above the tile bottom.
    assert_eq!(
        b.rect(),
        IRect::new(960 - 96, 1032 + 26 - 192, 960 + 96, 1032 + 26)
    );
}

#[test]
fn walking_stays_on_the_floor_facing_se_or_sw() {
    let mut b = body_on(&[hd()]);
    for f in trace(&mut b, 60_000) {
        // (An autonomous stunt may start after the first half minute: skip its frames.)
        if matches!(f.mode, AnimState::Run | AnimState::Idle) && f.prop.is_none() {
            assert_eq!(f.pos.y, FLOOR);
        }
        if f.mode == AnimState::Run {
            assert!(matches!(f.key.dir, Direction::SE | Direction::SW));
        }
    }
}

#[test]
fn walking_direction_matches_horizontal_travel() {
    let mut b = body_on(&[hd()]);
    let mut prev = pos(&b).x;
    for f in trace(&mut b, 30_000) {
        if f.mode == AnimState::Run && f.pos.x != prev && f.events.is_empty() {
            assert_eq!(f.key.dir.faces_right(), f.pos.x > prev);
        }
        prev = f.pos.x;
    }
}

#[test]
fn walk_speed_follows_the_sprite_scale() {
    let speed = |dpi: u32| {
        let m = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 3840, 2160), 48, dpi);
        let mut b = body_on(&[m]);
        let x0 = pos(&b).x;
        run(&mut b, 1_000);
        (pos(&b).x - x0).abs()
    };
    let (s2, s3) = (speed(96), speed(144));
    assert!(s2 > 20.0, "Rocky walks ({s2} px/s at 2x)");
    assert!(
        (s3 / s2 - 1.5).abs() < 0.05,
        "3x walks 1.5x as fast: {s2} vs {s3}"
    );
}

#[test]
fn walk_to_arrives_and_stops() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::WalkTo { x: 400 });
    let frames = trace(&mut b, 20_000);
    let arrived: Vec<_> = frames
        .iter()
        .flat_map(|f| f.events.iter())
        .filter(|e| **e == BodyEvent::Arrived)
        .collect();
    assert_eq!(arrived.len(), 1);
    assert_eq!(pos(&b), Vec2::new(400.0, FLOOR));
    assert_eq!(b.mode(), AnimState::Idle);
    assert_eq!(b.pose().1.dir, Direction::SW, "he walked left");
}

#[test]
fn walk_to_clamps_to_the_walkable_floor() {
    let mut b = body_on(&[hd()]);
    walk_to(&mut b, -1_000);
    assert_eq!(pos(&b), Vec2::new(MARGIN, FLOOR));
}

#[test]
fn walk_to_where_he_stands_arrives_at_once() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::WalkTo { x: 960 });
    let mut events = Vec::new();
    b.step(FRAME_MS, &mut events);
    assert_eq!(events, [BodyEvent::Arrived]);
    assert_eq!(pos(&b).x, 960.0);
}

#[test]
fn footsteps_follow_the_walk_cycle() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::WalkTo { x: 1800 });
    let events = run(&mut b, 5_000);
    let steps = count(&events, |e| *e == BodyEvent::Footstep);
    // Two footfalls per 10-frame run cycle at 12 fps: one every 5/12 s.
    assert!((11..=13).contains(&steps), "{steps} footsteps in 5 s");
    b.command(BodyCommand::Stop);
    let events = run(&mut b, 5_000);
    assert_eq!(count(&events, |e| *e == BodyEvent::Footstep), 0);
}

#[test]
fn side_taskbar_is_a_wall() {
    let bounds = IRect::from_xywh(0, 0, 1920, 1080);
    let work = IRect::new(0, 0, 1860, 1080); // taskbar docked on the right
    let mut b = body_on(&[Monitor::new(bounds, work, 96)]);
    assert_eq!(
        pos(&b).y,
        1080.0,
        "no bottom taskbar: he stands on the screen bottom"
    );
    walk_to(&mut b, 1919);
    assert_eq!(pos(&b).x, 1860.0 - MARGIN);
}

// =====================================================================================
// Multi-monitor
// =====================================================================================

#[test]
fn steps_across_to_an_adjacent_monitor_on_the_same_floor() {
    let mut b = body_on(&[hd(), hd_at(1920, 0)]);
    walk_to(&mut b, 5_000);
    b.command(BodyCommand::Roam);
    let frames = trace(&mut b, 3_000);
    let events: Vec<_> = frames.iter().flat_map(|f| f.events.clone()).collect();
    assert!(events.contains(&BodyEvent::MonitorChanged { index: 1 }));
    assert!(!events.iter().any(landed), "no fall between level floors");
    assert!(frames.iter().all(|f| f.pos.y == FLOOR));
    assert!(pos(&b).x > 1920.0);
}

#[test]
fn walks_off_a_ledge_onto_a_lower_monitor() {
    let lower = hd_at(1920, 200); // floor at 1232
    let mut b = body_on(&[hd(), lower]);
    walk_to(&mut b, 5_000);
    b.command(BodyCommand::Roam);
    let frames = trace(&mut b, 5_000);
    let events: Vec<_> = frames.iter().flat_map(|f| f.events.clone()).collect();
    let changed = events
        .iter()
        .position(|e| *e == BodyEvent::MonitorChanged { index: 1 });
    let land = events.iter().position(landed);
    assert!(changed.is_some() && land.is_some(), "{events:?}");
    assert!(changed < land);
    assert!(frames.iter().any(|f| f.mode == AnimState::Fall));
    assert_eq!(pos(&b).y, 1232.0);
}

#[test]
fn a_higher_neighbour_floor_is_a_wall() {
    let higher = hd_at(1920, -400); // floor at 632
    let mut b = body_on(&[hd(), higher]);
    walk_to(&mut b, 5_000);
    assert_eq!(pos(&b).x, 1920.0 - MARGIN);
    b.command(BodyCommand::Roam);
    let events = run(&mut b, 2_000);
    assert!(events.contains(&BodyEvent::Turned));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, BodyEvent::MonitorChanged { .. }))
    );
}

#[test]
fn steps_up_a_tiny_ledge_without_falling() {
    let mut b = body_on(&[hd(), hd_at(1920, -2)]); // 2 px higher floor
    walk_to(&mut b, 5_000);
    b.command(BodyCommand::Roam);
    let frames = trace(&mut b, 3_000);
    assert!(frames.iter().all(|f| f.mode != AnimState::Fall));
    assert!(pos(&b).x > 1920.0);
    assert_eq!(pos(&b).y, 1030.0);
}

#[test]
fn unplugging_rockys_monitor_rehomes_him() {
    let mut b = body_on(&[hd(), hd_at(1920, 0)]);
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(3000.0, FLOOR),
    });
    run(&mut b, FRAME_MS);
    b.set_monitors(&[hd()]);
    let p = pos(&b);
    assert!((MARGIN..=1920.0 - MARGIN).contains(&p.x), "{p:?}");
    assert_eq!(p.y, FLOOR);
    let events = run(&mut b, FRAME_MS);
    assert!(events.contains(&BodyEvent::MonitorChanged { index: 0 }));
}

#[test]
fn taskbar_resize_keeps_feet_flush() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    let taller = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 96, 96);
    b.set_monitors(&[taller]);
    assert_eq!(pos(&b).y, 984.0);
    let auto_hidden = Monitor::new(
        IRect::from_xywh(0, 0, 1920, 1080),
        IRect::from_xywh(0, 0, 1920, 1080),
        96,
    );
    b.set_monitors(&[auto_hidden]);
    assert_eq!(pos(&b).y, 1080.0);
    assert_eq!(b.mode(), AnimState::Idle);
}

#[test]
fn reordering_the_monitor_list_is_not_a_move() {
    let mut b = body_on(&[hd(), hd_at(1920, 0)]);
    b.command(BodyCommand::Stop);
    run(&mut b, FRAME_MS);
    b.set_monitors(&[hd_at(1920, 0), hd()]);
    let events = run(&mut b, 1_000);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(pos(&b), Vec2::new(960.0, FLOOR));
}

#[test]
fn dpi_change_updates_scale_and_rect() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    let hi_dpi = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 144);
    b.set_monitors(&[hi_dpi]);
    assert_eq!(b.scale(), 3);
    assert_eq!(b.rect().size(), IVec2::new(288, 288));
    b.set_scale_override(Some(5));
    assert_eq!(b.scale(), 5);
    assert_eq!(b.rect(), sprite_rect(pos(&b).round(), 5));
}

#[test]
fn rect_follows_the_rounded_foot_anchor() {
    let mut b = body_on(&[hd()]);
    for f in trace(&mut b, 5_000) {
        assert_eq!(b.rect().size().x, TILE_PX as i32 * 2);
        let _ = f;
    }
    assert_eq!(b.rect(), sprite_rect(pos(&b).round(), 2));
}

#[test]
fn empty_monitor_list_freezes_the_body() {
    let mut b = body_on(&[hd()]);
    run(&mut b, 500);
    let before = b.pose();
    b.set_monitors(&[]);
    let events = run(&mut b, 5_000);
    assert!(events.is_empty());
    assert_eq!(b.pose().0, before.0);
    b.set_monitors(&[hd()]);
    run(&mut b, 500);
    assert!(pos(&b).is_finite());
}

#[test]
fn a_new_body_waits_for_monitors() {
    let mut b = Body::new(1);
    let mut events = Vec::new();
    b.step(1_000, &mut events);
    assert!(events.is_empty());
    assert_eq!(b.pose(), (Vec2::ZERO, AnimKey::default()));
    assert_eq!(b.active_prop(), None);
    assert_eq!(b.scale(), 2);
    assert_eq!(b.mode(), AnimState::Idle);
}

// =====================================================================================
// Gravity, landing, drag and throw
// =====================================================================================

#[test]
fn teleport_mid_air_falls_and_lands_on_the_floor() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop); // gravity still applies to a stopped Rocky
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(500.0, 400.0),
    });
    assert_eq!(b.mode(), AnimState::Fall);
    assert_eq!(b.pose().1.state, AnimState::Fall);
    // 25 ms frames are a whole number of physics substeps, so per-frame drops compare.
    let mut ys = vec![pos(&b).y];
    let mut landed_at = None;
    for i in 0..120 {
        let mut events = Vec::new();
        b.step(25, &mut events);
        if events.iter().any(landed) {
            landed_at.get_or_insert(i);
        }
        if landed_at.is_none() {
            ys.push(pos(&b).y);
        }
    }
    assert!(landed_at.is_some(), "never landed");
    for w in ys.windows(3) {
        assert!(w[2] - w[1] > w[1] - w[0], "not accelerating: {w:?}");
    }
    assert_eq!(pos(&b), Vec2::new(500.0, FLOOR));
}

#[test]
fn landing_speed_grows_with_drop_height() {
    let mut b = body_on(&[hd()]);
    let low = drop_from(&mut b, Vec2::new(500.0, 900.0));
    let high = drop_from(&mut b, Vec2::new(500.0, 200.0));
    assert!(
        low > 100.0,
        "a 132 px drop still lands with some speed ({low})"
    );
    assert!(high > low * 2.0, "{high} vs {low}");
    // Free fall: v^2 grows linearly with the height (832 px vs 132 px).
    let ratio = (high / low).powi(2);
    assert!((ratio - 832.0 / 132.0).abs() < 0.6, "v^2 ratio {ratio}");
}

#[test]
fn landing_has_a_damped_micro_bounce() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(500.0, 300.0),
    });
    let frames = trace(&mut b, 4_000);
    let land = frames
        .iter()
        .position(|f| f.events.iter().any(landed))
        .unwrap();
    let after = &frames[land..];
    let peak = after.iter().map(|f| f.pos.y).fold(f32::MAX, f32::min);
    let bounce = FLOOR - peak;
    assert!(bounce > 1.0, "he bounces a little ({bounce} px)");
    assert!(
        bounce < 0.15 * (FLOOR - 300.0),
        "but only a little ({bounce} px)"
    );
    let lands = count(
        &frames
            .iter()
            .flat_map(|f| f.events.clone())
            .collect::<Vec<_>>(),
        landed,
    );
    assert_eq!(lands, 1, "one Landed per fall");
    assert_eq!(pos(&b).y, FLOOR);
}

#[test]
fn resumes_walking_after_landing() {
    let mut b = body_on(&[hd()]);
    drop_from(&mut b, Vec2::new(800.0, 500.0));
    let frames = trace(&mut b, 1_500);
    assert!(frames.iter().any(|f| f.mode == AnimState::Run));
}

#[test]
fn stop_while_airborne_still_falls_then_holds() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(500.0, 500.0),
    });
    b.command(BodyCommand::Stop);
    assert!(run_until_event(&mut b, 3_000, landed).is_some());
    run(&mut b, 1_000);
    assert_eq!(pos(&b), Vec2::new(500.0, FLOOR));
    assert_eq!(b.mode(), AnimState::Idle);
}

#[test]
fn teleport_is_clamped_onto_valid_ground() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(700.0, 1070.0), // inside the taskbar
    });
    assert_eq!(pos(&b), Vec2::new(700.0, FLOOR));
    assert_ne!(b.mode(), AnimState::Fall);
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(-400.0, FLOOR),
    });
    assert_eq!(pos(&b), Vec2::new(MARGIN, FLOOR));
}

#[test]
fn drop_without_motion_falls_straight_down() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::DragStart { cursor: pos(&b) });
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(600.0, 400.0),
    });
    run(&mut b, 500); // held still
    b.command(BodyCommand::DragEnd {
        cursor: Vec2::new(600.0, 400.0),
    });
    assert!(run_until_event(&mut b, 3_000, landed).is_some());
    assert_eq!(pos(&b).x, 600.0);
}

/// Fling Rocky from `start` by `per_frame` px per 16 ms frame for 6 frames.
fn fling(b: &mut Body, start: Vec2, per_frame: Vec2) -> Vec2 {
    b.command(BodyCommand::DragStart { cursor: pos(b) });
    b.command(BodyCommand::DragMove { cursor: start });
    let mut events = Vec::new();
    let mut c = start;
    for _ in 0..6 {
        b.step(16, &mut events);
        c += per_frame;
        b.command(BodyCommand::DragMove { cursor: c });
    }
    b.command(BodyCommand::DragEnd { cursor: c });
    c
}

#[test]
fn throw_carries_the_cursor_velocity() {
    let mut b = body_on(&[hd()]);
    let release = fling(&mut b, Vec2::new(400.0, 500.0), Vec2::new(16.0, 0.0)); // 1000 px/s
    assert_eq!(b.mode(), AnimState::Fall);
    assert!(b.pose().1.dir.faces_right());
    run(&mut b, 100);
    let dx = pos(&b).x - release.x;
    assert!((70.0..=110.0).contains(&dx), "flew {dx} px in 0.1 s");
    assert!(run_until_event(&mut b, 5_000, landed).is_some());
    assert!(pos(&b).x > release.x + 300.0, "an arc, not a drop");
}

#[test]
fn throw_left_faces_left() {
    let mut b = body_on(&[hd()]);
    let release = fling(&mut b, Vec2::new(1400.0, 500.0), Vec2::new(-12.0, -6.0));
    assert!(!b.pose().1.dir.faces_right());
    run(&mut b, 200);
    assert!(pos(&b).x < release.x);
}

#[test]
fn throw_upwards_rises_then_falls_and_keeps_his_head_on_screen() {
    let mut b = body_on(&[hd()]);
    let release = fling(&mut b, Vec2::new(900.0, 600.0), Vec2::new(0.0, -40.0)); // 2500 px/s up
    let frames = trace(&mut b, 6_000);
    let top = frames.iter().map(|f| f.pos.y).fold(f32::MAX, f32::min);
    assert!(top < release.y - 50.0, "he flew up (top {top})");
    assert!(
        top >= 88.0,
        "head (44 px x2 above the feet) stays below y=0: {top}"
    );
    assert!(frames.iter().flat_map(|f| f.events.iter()).any(landed));
    assert_eq!(pos(&b).y, FLOOR);
}

#[test]
fn throw_into_a_wall_bounces_back() {
    let mut b = body_on(&[hd()]);
    fling(&mut b, Vec2::new(1700.0, 500.0), Vec2::new(40.0, 0.0)); // 2500 px/s right
    let frames = trace(&mut b, 3_000);
    let max_x = frames.iter().map(|f| f.pos.x).fold(f32::MIN, f32::max);
    assert!(max_x <= 1920.0 - MARGIN, "{max_x}");
    let land_x = pos(&b).x;
    assert!(land_x < max_x, "rebounded off the screen edge");
}

#[test]
fn drag_onto_another_monitor_and_drop_lands_there() {
    let lower = hd_at(1920, 200);
    let mut b = body_on(&[hd(), lower]);
    b.command(BodyCommand::DragStart { cursor: pos(&b) });
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(2500.0, 700.0),
    });
    let mut events = run(&mut b, 300);
    assert_eq!(
        events,
        [BodyEvent::MonitorChanged { index: 1 }],
        "carried across"
    );
    b.command(BodyCommand::DragEnd {
        cursor: Vec2::new(2500.0, 700.0),
    });
    b.command(BodyCommand::Stop); // so he stays where he lands instead of roaming off
    events.extend(run(&mut b, 4_000));
    assert!(events.iter().any(landed));
    assert_eq!(pos(&b), Vec2::new(2500.0, 1232.0));
}

#[test]
fn releasing_on_the_floor_is_not_a_fall() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::DragStart { cursor: pos(&b) });
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(500.0, FLOOR),
    });
    run(&mut b, 300);
    b.command(BodyCommand::DragEnd {
        cursor: Vec2::new(500.0, FLOOR),
    });
    let events = run(&mut b, 1_000);
    assert!(!events.iter().any(landed), "{events:?}");
    assert_eq!(pos(&b).y, FLOOR);
}

// =====================================================================================
// Free Roam
// =====================================================================================

#[test]
fn free_roam_moves_diagonally_in_all_four_iso_directions() {
    let mut b = free_body();
    let frames = trace(&mut b, 180_000);
    let mut dirs = std::collections::BTreeSet::new();
    for w in frames.windows(2) {
        if w[1].mode == AnimState::Run && w[0].mode == AnimState::Run && w[1].pos != w[0].pos {
            dirs.insert(w[1].key.dir);
            let d = w[1].pos - w[0].pos;
            assert!(d.x != 0.0 && d.y != 0.0, "never straight: {d:?}");
        }
    }
    assert_eq!(dirs.len(), 4, "{dirs:?}");
}

#[test]
fn free_roam_stays_inside_the_work_area_margins() {
    let mut b = free_body();
    for f in trace(&mut b, 300_000) {
        assert!((MARGIN..=1920.0 - MARGIN).contains(&f.pos.x), "{:?}", f.pos);
        assert!((134.0..=FLOOR).contains(&f.pos.y), "{:?}", f.pos);
    }
}

#[test]
fn free_roam_bounces_emit_turned() {
    let mut b = free_body();
    let events = run(&mut b, 300_000);
    assert!(events.contains(&BodyEvent::Turned));
    assert!(!events.iter().any(landed), "no gravity in free roam");
}

#[test]
fn free_roam_pauses_now_and_then() {
    let mut b = free_body();
    let frames = trace(&mut b, 30_000);
    assert!(frames.iter().any(|f| f.mode == AnimState::Idle));
    assert!(frames.iter().any(|f| f.mode == AnimState::Run));
}

#[test]
fn free_roam_never_starts_stunts_on_its_own() {
    let mut b = free_body();
    let events = run(&mut b, 1_200_000);
    assert!(!events.contains(&BodyEvent::ClimbStarted));
}

#[test]
fn leaving_free_roam_mid_air_drops_him_to_the_floor() {
    let mut b = free_body();
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(900.0, 400.0),
    });
    assert_eq!(pos(&b), Vec2::new(900.0, 400.0), "no gravity in free roam");
    run(&mut b, 500);
    assert!(pos(&b).y < 600.0);
    b.set_free_roam(false);
    assert_eq!(b.mode(), AnimState::Fall);
    assert!(run_until_event(&mut b, 4_000, landed).is_some());
    run(&mut b, 500);
    assert_eq!(pos(&b).y, FLOOR);
}

#[test]
fn entering_free_roam_lifts_off_the_floor() {
    let mut b = body_on(&[hd()]);
    run(&mut b, 1_000);
    b.set_free_roam(true);
    let frames = trace(&mut b, 20_000);
    assert!(frames.iter().any(|f| f.pos.y < FLOOR - 50.0));
}

// =====================================================================================
// Xenonite stunt: ladder -> zipline -> fall -> land
// =====================================================================================

fn ladder_of(p: Option<Prop>) -> Option<(i32, i32, i32, f32)> {
    match p {
        Some(Prop::Ladder {
            x,
            bottom_y,
            top_y,
            progress,
        }) => Some((x, bottom_y, top_y, progress)),
        _ => None,
    }
}

fn zipline_of(p: Option<Prop>) -> Option<(IVec2, IVec2, f32, f32)> {
    match p {
        Some(Prop::Zipline {
            from,
            to,
            sag,
            progress,
        }) => Some((from, to, sag, progress)),
        _ => None,
    }
}

#[test]
fn stunt_full_lifecycle() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    run(&mut b, 100);
    b.command(BodyCommand::BuildStunt);
    let start_x = pos(&b).x;
    let frames = trace(&mut b, 40_000);
    let events: Vec<_> = frames.iter().flat_map(|f| f.events.clone()).collect();

    // Event order.
    let at = |pred: &dyn Fn(&BodyEvent) -> bool| events.iter().position(pred);
    let climb = at(&|e| *e == BodyEvent::ClimbStarted).expect("no ClimbStarted");
    let zip = at(&|e| *e == BodyEvent::ZipStarted).expect("no ZipStarted");
    let land = at(&|e| landed(e)).expect("no Landed");
    let done = at(&|e| *e == BodyEvent::StuntFinished).expect("no StuntFinished");
    assert!(climb < zip && zip < land && land < done, "{events:?}");
    assert_eq!(count(&events, |e| *e == BodyEvent::StuntFinished), 1);

    // Ladder: anchored on the floor under Rocky, 40-65 % of the work height, built up.
    let ladders: Vec<_> = frames.iter().filter_map(|f| ladder_of(f.prop)).collect();
    assert!(!ladders.is_empty());
    let (lx, bottom, top, _) = ladders[0];
    assert_eq!(lx as f32, start_x);
    assert_eq!(bottom, 1032);
    let h = (bottom - top) as f32;
    assert!(
        (0.40 * 1032.0 - 1.0..=0.65 * 1032.0 + 1.0).contains(&h),
        "height {h}"
    );
    for w in ladders.windows(2) {
        assert!(w[1].3 >= w[0].3, "build progress never goes back");
        assert_eq!(
            (w[1].0, w[1].1, w[1].2),
            (lx, bottom, top),
            "the ladder stays put"
        );
    }
    assert!(ladders[0].3 < 0.1);
    assert_eq!(ladders.last().unwrap().3, 1.0);

    // Climbing: on the ladder column, going up, fully built ladder.
    let climbing: Vec<_> = frames
        .iter()
        .filter(|f| f.mode == AnimState::Climb)
        .collect();
    assert!(climbing.len() > 10);
    for w in climbing.windows(2) {
        assert_eq!(w[1].pos.x, lx as f32);
        assert!(w[1].pos.y <= w[0].pos.y);
        assert_eq!(ladder_of(w[1].prop).unwrap().3, 1.0);
        assert_eq!(w[1].key.state, AnimState::Climb);
    }

    // Zipline: from above the ladder top, sloping down across the monitor, sagging.
    let zips: Vec<_> = frames.iter().filter(|f| f.mode == AnimState::Zip).collect();
    assert!(zips.len() > 10);
    let (from, to, sag, progress) = zipline_of(zips[0].prop).expect("zipline while zipping");
    assert_eq!(progress, 1.0);
    assert_eq!(from.x, lx);
    assert!(from.y < top, "the cable starts above the ladder top");
    assert!(from.y >= 0);
    assert!(to.y > from.y, "downhill");
    assert!(to.y + 128 < 1032, "his feet clear the floor at the far end");
    assert!((64..=1856).contains(&to.x));
    assert!(
        (to.x - from.x).abs() as f32 >= 0.25 * 1920.0,
        "across the screen"
    );
    assert!(sag > 0.0);
    for f in &zips {
        // Hanging under the cable: his claws (64 px x2 above the feet) at the cable.
        let u = (f.pos.x - from.x as f32) / (to.x - from.x) as f32;
        assert!((-1e-3..=1.0 + 1e-3).contains(&u));
        let cable_y = from.y as f32 + (to.y - from.y) as f32 * u + 4.0 * sag * u * (1.0 - u);
        assert!(
            (f.pos.y - 128.0 - cable_y).abs() < 1.0,
            "off the cable at u={u}"
        );
        assert_eq!(f.key.dir.faces_right(), to.x > from.x);
        assert_eq!(f.key.state, AnimState::Zip);
    }

    // Detach: no prop, falling, then back on the floor walking.
    let after_zip = frames
        .iter()
        .rposition(|f| f.mode == AnimState::Zip)
        .unwrap();
    assert_eq!(frames[after_zip + 1].prop, None);
    assert_eq!(frames[after_zip + 1].mode, AnimState::Fall);
    assert_eq!(b.active_prop(), None);
    assert_eq!(pos(&b).y, FLOOR);
}

#[test]
fn zipline_accelerates_under_gravity() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    b.command(BodyCommand::BuildStunt);
    let frames = trace(&mut b, 40_000);
    let zips: Vec<_> = frames.iter().filter(|f| f.mode == AnimState::Zip).collect();
    let n = zips.len();
    assert!(n > 20);
    let speed = |i: usize| zips[i + 1].pos.distance(zips[i].pos);
    assert!(
        speed(n - 3) > speed(1) * 1.5,
        "{} -> {}",
        speed(1),
        speed(n - 3)
    );
}

#[test]
fn stunt_never_leaves_the_monitor() {
    for seed in 0..12 {
        let mut b = Body::new(seed);
        b.set_monitors(&[hd()]);
        run(&mut b, 2_000 + seed as u32 * 700);
        b.command(BodyCommand::BuildStunt);
        for f in trace(&mut b, 40_000) {
            // engine.py's margin: the foot anchor stays 64 px inside the sides.
            assert!(
                (MARGIN..=1920.0 - MARGIN).contains(&f.pos.x),
                "seed {seed}: {:?}",
                f.pos
            );
            assert!(
                f.pos.y - 128.0 >= 0.0,
                "seed {seed}: head off-screen {:?}",
                f.pos
            );
            assert!(f.pos.y <= FLOOR);
            if let Some(Prop::Zipline { from, to, .. }) = f.prop {
                assert!(from.y >= 0 && to.x >= 0 && to.x <= 1920, "seed {seed}");
            }
        }
    }
}

#[test]
fn cancel_stunt_while_climbing_drops_the_prop_and_falls() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    b.command(BodyCommand::BuildStunt);
    run_until_event(&mut b, 10_000, |e| *e == BodyEvent::ClimbStarted).unwrap();
    run(&mut b, 1_000);
    assert!(pos(&b).y < FLOOR - 50.0);
    b.command(BodyCommand::CancelStunt);
    assert_eq!(b.active_prop(), None);
    assert_eq!(b.mode(), AnimState::Fall);
    let events = run(&mut b, 4_000);
    assert!(events.iter().any(landed));
    assert!(events.contains(&BodyEvent::StuntFinished));
    assert!(!events.contains(&BodyEvent::ZipStarted));
    assert_eq!(pos(&b).y, FLOOR);
}

#[test]
fn cancel_stunt_while_building_finishes_on_the_spot() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    b.command(BodyCommand::BuildStunt);
    run(&mut b, 300);
    assert!(ladder_of(b.active_prop()).is_some());
    b.command(BodyCommand::CancelStunt);
    assert_eq!(b.active_prop(), None);
    let events = run(&mut b, 100);
    assert_eq!(events, [BodyEvent::StuntFinished]);
    assert_eq!(pos(&b).y, FLOOR);
}

#[test]
fn drag_start_clears_the_stunt_prop() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::BuildStunt);
    run_until_event(&mut b, 10_000, |e| *e == BodyEvent::ClimbStarted).unwrap();
    b.command(BodyCommand::DragStart { cursor: pos(&b) });
    assert_eq!(b.active_prop(), None);
    assert_eq!(b.mode(), AnimState::Dragged);
    let events = run(&mut b, 3_000);
    assert!(!events.contains(&BodyEvent::ZipStarted));
    b.command(BodyCommand::DragEnd { cursor: pos(&b) });
    let events = run(&mut b, 4_000);
    assert!(events.contains(&BodyEvent::StuntFinished), "{events:?}");
}

#[test]
fn stop_clears_the_stunt_prop() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::BuildStunt);
    run_until_event(&mut b, 20_000, |e| *e == BodyEvent::ZipStarted).unwrap();
    assert!(zipline_of(b.active_prop()).is_some());
    b.command(BodyCommand::Stop);
    assert_eq!(b.active_prop(), None);
    let events = run(&mut b, 5_000);
    assert!(events.iter().any(landed));
    assert!(events.contains(&BodyEvent::StuntFinished));
    assert_eq!(b.mode(), AnimState::Idle, "stopped after the fall");
}

#[test]
fn monitor_change_clears_the_stunt_prop() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::BuildStunt);
    run_until_event(&mut b, 10_000, |e| *e == BodyEvent::ClimbStarted).unwrap();
    let shorter = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 120, 96);
    b.set_monitors(&[shorter]);
    assert_eq!(b.active_prop(), None);
    let events = run(&mut b, 5_000);
    assert!(events.contains(&BodyEvent::StuntFinished));
    assert_eq!(pos(&b).y, 960.0);
}

#[test]
fn unchanged_monitor_list_keeps_the_stunt() {
    let mut b = body_on(&[hd(), hd_at(1920, 0)]);
    b.command(BodyCommand::BuildStunt);
    run_until_event(&mut b, 10_000, |e| *e == BodyEvent::ClimbStarted).unwrap();
    b.set_monitors(&[hd(), hd_at(1920, 0)]);
    assert!(ladder_of(b.active_prop()).is_some());
}

#[test]
fn build_stunt_while_airborne_starts_after_landing() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(700.0, 300.0),
    });
    b.command(BodyCommand::BuildStunt);
    assert_eq!(b.active_prop(), None);
    let events = run(&mut b, 30_000);
    let land = events.iter().position(landed).unwrap();
    let climb = events
        .iter()
        .position(|e| *e == BodyEvent::ClimbStarted)
        .expect("the queued stunt ran");
    assert!(land < climb);
}

#[test]
fn build_stunt_twice_runs_one_stunt() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    b.command(BodyCommand::BuildStunt);
    run(&mut b, 500);
    b.command(BodyCommand::BuildStunt);
    let events = run(&mut b, 40_000);
    assert_eq!(count(&events, |e| *e == BodyEvent::ClimbStarted), 1);
}

#[test]
fn build_stunt_on_a_tiny_monitor_finishes_at_once() {
    let tiny = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 320, 200), 20, 96);
    let mut b = body_on(&[tiny]);
    b.command(BodyCommand::Stop);
    b.command(BodyCommand::BuildStunt);
    assert_eq!(b.active_prop(), None);
    let events = run(&mut b, 100);
    assert_eq!(events, [BodyEvent::StuntFinished]);
}

#[test]
fn stunt_in_free_roam_drops_to_the_floor_first() {
    let mut b = free_body();
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(900.0, 500.0),
    });
    b.command(BodyCommand::BuildStunt);
    let events = run(&mut b, 40_000);
    let land = events.iter().position(landed).expect("fell to the floor");
    let climb = events.iter().position(|e| *e == BodyEvent::ClimbStarted);
    assert!(climb.is_some_and(|c| c > land), "{events:?}");
    assert!(events.contains(&BodyEvent::StuntFinished));
    let frames = trace(&mut b, 20_000);
    assert!(
        frames.iter().any(|f| f.pos.y < FLOOR - 50.0),
        "back to free roaming afterwards"
    );
}

#[test]
fn autonomous_stunts_are_occasional() {
    for seed in [1, 2, 3] {
        let mut b = Body::new(seed);
        b.set_monitors(&[hd()]);
        let events = run(&mut b, 20 * 60_000);
        let stunts = count(&events, |e| *e == BodyEvent::ClimbStarted);
        assert!(
            (1..=15).contains(&stunts),
            "seed {seed}: {stunts} stunts in 20 min"
        );
        // Every stunt finishes (one may still be running when the 20 minutes are up).
        let finished = count(&events, |e| *e == BodyEvent::StuntFinished);
        assert!(
            stunts - finished <= 1,
            "seed {seed}: {stunts} vs {finished}"
        );
    }
}

// =====================================================================================
// Determinism and invariants
// =====================================================================================

#[test]
fn same_seed_same_life() {
    let script = |b: &mut Body| {
        let mut log = Vec::new();
        for i in 0..400u32 {
            let mut events = Vec::new();
            b.step(17 + i % 23, &mut events);
            if i == 150 {
                b.command(BodyCommand::BuildStunt);
            }
            log.push((b.pose(), b.active_prop(), events));
        }
        log
    };
    let mut a = body_on(&[hd(), hd_at(1920, 120)]);
    let mut b = body_on(&[hd(), hd_at(1920, 120)]);
    assert_eq!(script(&mut a), script(&mut b));
    // A clone continues identically too.
    let mut c = a.clone();
    assert_eq!(script(&mut a), script(&mut c));
}

#[test]
fn different_seeds_lead_different_lives() {
    let path = |seed| {
        let mut b = Body::new(seed);
        b.set_monitors(&[hd()]);
        trace(&mut b, 20_000)
            .iter()
            .map(|f| f.pos.x)
            .collect::<Vec<_>>()
    };
    assert_ne!(path(1), path(2));
}

#[test]
fn step_is_frame_rate_independent() {
    // The fixed internal timestep makes 4 x 25 ms the same as 1 x 100 ms.
    let mut a = body_on(&[hd()]);
    let mut b = body_on(&[hd()]);
    a.command(BodyCommand::Teleport {
        foot: Vec2::new(300.0, 200.0),
    });
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(300.0, 200.0),
    });
    let (mut ea, mut eb) = (Vec::new(), Vec::new());
    for _ in 0..40 {
        for _ in 0..4 {
            a.step(25, &mut ea);
        }
        b.step(100, &mut eb);
        assert_eq!(a.pose(), b.pose());
    }
    assert_eq!(ea, eb);
}

#[test]
fn huge_dt_is_survivable() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(300.0, 200.0),
    });
    let mut events = Vec::new();
    b.step(u32::MAX, &mut events);
    b.step(u32::MAX, &mut events);
    assert!(pos(&b).is_finite());
    assert_eq!(pos(&b).y, FLOOR);
}

#[test]
fn non_finite_inputs_are_ignored() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::Stop);
    let before = pos(&b);
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(f32::NAN, 10.0),
    });
    b.command(BodyCommand::DragStart {
        cursor: Vec2::new(f32::INFINITY, 0.0),
    });
    assert_eq!(pos(&b), before);
    assert_eq!(b.mode(), AnimState::Idle);
    b.command(BodyCommand::DragStart { cursor: before });
    b.command(BodyCommand::DragMove {
        cursor: Vec2::new(f32::NAN, f32::NAN),
    });
    b.command(BodyCommand::DragEnd {
        cursor: Vec2::new(f32::NEG_INFINITY, 3.0),
    });
    run(&mut b, 3_000);
    assert!(pos(&b).is_finite());
}

#[test]
fn chaos_keeps_every_invariant() {
    let monitors = [
        hd(),
        Monitor::with_bottom_taskbar(IRect::from_xywh(1920, -200, 2560, 1440), 60, 144),
        Monitor::with_bottom_taskbar(IRect::from_xywh(-1280, 300, 1280, 1024), 40, 120),
    ];
    let desktop = IRect::new(-1280, -200, 4480, 1324);
    for seed in 0..6u64 {
        let mut b = Body::new(seed);
        b.set_monitors(&monitors);
        let mut rng = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut next = move |n: u64| {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (rng >> 33) % n
        };
        let mut dragging = false;
        for i in 0..3_000 {
            let r = next(100);
            let cursor = Vec2::new(next(6000) as f32 - 1500.0, next(2000) as f32 - 400.0);
            match r {
                0 => b.command(BodyCommand::Roam),
                1 => b.command(BodyCommand::Stop),
                2 => b.command(BodyCommand::BuildStunt),
                3 => b.command(BodyCommand::CancelStunt),
                4 => b.command(BodyCommand::WalkTo {
                    x: next(6000) as i32 - 1500,
                }),
                5 => b.command(BodyCommand::Teleport { foot: cursor }),
                6 if !dragging => {
                    dragging = true;
                    b.command(BodyCommand::DragStart { cursor });
                }
                7..=9 if dragging => b.command(BodyCommand::DragMove { cursor }),
                10 if dragging => {
                    dragging = false;
                    b.command(BodyCommand::DragEnd { cursor });
                }
                11 => b.set_free_roam(next(2) == 0),
                12 => b.set_scale_override([None, Some(1), Some(4)][next(3) as usize]),
                13 => b.set_monitors(&monitors[..1 + next(3) as usize]),
                14 => b.set_monitors(&monitors),
                _ => {}
            }
            let mut events = Vec::new();
            b.step(1 + next(80) as u32, &mut events);
            let (p, key) = b.pose();
            assert!(p.is_finite(), "seed {seed} step {i}: {p:?}");
            assert!(
                desktop.contains_point(p) || p.y == desktop.bottom as f32,
                "seed {seed} step {i}: {p:?} left the desktop"
            );
            assert_eq!(key.state, b.mode());
            let s = b.scale() as i32;
            assert_eq!(b.rect().size(), IVec2::new(96 * s, 96 * s));
            if let Some(prop) = b.active_prop() {
                assert!(
                    (0.0..=1.0).contains(&prop.progress()),
                    "seed {seed}: {prop:?}"
                );
                if let Prop::Zipline { sag, .. } = prop {
                    assert!(sag.is_finite() && sag >= 0.0);
                }
                if let Prop::Ladder {
                    top_y, bottom_y, ..
                } = prop
                {
                    assert!(top_y < bottom_y);
                }
            }
            for e in &events {
                if let BodyEvent::Landed { speed } = e {
                    assert!(speed.is_finite() && *speed >= 0.0);
                }
                if let BodyEvent::MonitorChanged { index } = e {
                    assert!(*index < monitors.len());
                }
            }
        }
    }
}

// =====================================================================================
// Rocky's ship Blip-A: the hull roof, Call Rocky's ladder, and the strict prop clean-up
// =====================================================================================

/// A 496 x 428 ship window with its roof at y = 500.
const SHIP: IRect = IRect::new(600, 500, 1096, 928);
const ROOF: f32 = 500.0;

/// Rocky standing on the ship's roof.
fn on_ship() -> Body {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::SetShipRect(Some(SHIP)));
    drop_from(&mut b, Vec2::new(850.0, 300.0));
    assert!(b.is_on_ship(), "landed on the hull: {:?}", pos(&b));
    b
}

/// Call Rocky from the taskbar at `x`; returns the trace until `ShipBoarded`.
fn climb_from(b: &mut Body, x: f32) -> Vec<Frame> {
    b.command(BodyCommand::SetShipRect(Some(SHIP)));
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(x, FLOOR),
    });
    run(b, 600);
    b.command(BodyCommand::ClimbToShip);
    let mut frames = Vec::new();
    for _ in 0..2_000 {
        let f = trace(b, FRAME_MS).pop().unwrap();
        let done = f.events.contains(&BodyEvent::ShipBoarded);
        frames.push(f);
        if done {
            return frames;
        }
    }
    panic!("never boarded");
}

#[test]
fn rocky_lands_on_the_hull_roof_and_walks_along_it() {
    let mut b = on_ship();
    assert_eq!(pos(&b).y, ROOF);
    let roof = b.ship_roof().unwrap();
    assert_eq!((roof.left, roof.right, roof.y), (600.0, 1096.0, ROOF));
    b.command(BodyCommand::Roam);
    let frames = trace(&mut b, 1_500);
    assert!(frames.iter().all(|f| f.pos.y == ROOF), "walks on the roof");
    assert!(
        frames.first().unwrap().pos.x != frames.last().unwrap().pos.x,
        "and walks"
    );
}

#[test]
fn walking_off_the_hull_drops_him_to_the_taskbar() {
    let mut b = on_ship();
    b.command(BodyCommand::Roam);
    // He turns back at the hull's ends a few times, then walks off one.
    let t = run_until_event(&mut b, 200_000, landed);
    assert!(t.is_some(), "he eventually wanders off an end");
    assert!(!b.is_on_ship());
    let x = pos(&b).x;
    run(&mut b, 2_000);
    assert_eq!(pos(&b).y, FLOOR, "down on the taskbar");
    assert!(
        !(600.0 + 40.0..1096.0 - 40.0).contains(&x),
        "fell off an end, not through: {x}"
    );
}

#[test]
fn the_hull_carries_him_when_the_window_moves() {
    let mut b = on_ship();
    let x = pos(&b).x;
    let moved = SHIP.offset(IVec2::new(120, -60));
    b.command(BodyCommand::SetShipRect(Some(moved)));
    assert_eq!(pos(&b), Vec2::new(x + 120.0, ROOF - 60.0));
    assert!(b.is_on_ship());
    let events = run(&mut b, 1_000);
    assert_eq!(count(&events, landed), 0, "no fall");
}

#[test]
fn minimizing_the_ship_drops_him_with_a_bounce() {
    let mut b = on_ship();
    b.command(BodyCommand::SetShipRect(None));
    assert!(!b.is_on_ship());
    assert_eq!(b.ship_roof(), None);
    let frames = trace(&mut b, 4_000);
    assert_eq!(frames[0].mode, AnimState::Fall, "falls at once");
    let touch = frames
        .iter()
        .position(|f| f.pos.y == FLOOR)
        .expect("reaches the taskbar");
    assert!(
        frames[touch..].iter().any(|f| f.pos.y < FLOOR - 1.0),
        "a gentle bounce off the taskbar"
    );
    assert_eq!(frames.last().unwrap().pos.y, FLOOR);
    assert!(frames.iter().any(|f| f.events.iter().any(landed)));
    assert_ne!(b.mode(), AnimState::Fall);
}

#[test]
fn climb_to_ship_builds_a_ladder_climbs_it_and_clears_it() {
    let mut b = body_on(&[hd()]);
    let frames = climb_from(&mut b, 300.0);
    let ladders: Vec<Prop> = frames.iter().filter_map(|f| f.prop).collect();
    assert!(!ladders.is_empty(), "a ladder goes up");
    for p in &ladders {
        let Prop::Ladder {
            x, bottom_y, top_y, ..
        } = *p
        else {
            panic!("only a ladder: {p:?}");
        };
        assert_eq!((bottom_y, top_y), (FLOOR as i32, SHIP.top));
        assert!((SHIP.left..SHIP.right).contains(&x), "under the hull: {x}");
    }
    assert!(frames.iter().any(|f| f.mode == AnimState::Climb));
    assert!(
        frames
            .iter()
            .any(|f| f.events.contains(&BodyEvent::ClimbStarted))
    );
    // Approach first: he walks right, towards the ship.
    assert!(frames[0].pos.x > 300.0 && frames[0].prop.is_none());
    // Arrived: on the roof, the ladder gone.
    assert!(b.is_on_ship());
    assert_eq!(pos(&b).y, ROOF);
    assert_eq!(b.active_prop(), None);
    assert_eq!(frames.last().unwrap().prop, None);
}

#[test]
fn climb_to_ship_on_the_roof_already_just_reports_boarded() {
    let mut b = on_ship();
    b.command(BodyCommand::ClimbToShip);
    let events = run(&mut b, FRAME_MS);
    assert_eq!(count(&events, |e| *e == BodyEvent::ShipBoarded), 1);
    assert_eq!(b.active_prop(), None);
}

#[test]
fn climb_to_ship_without_a_usable_roof_is_cancelled() {
    // No ship.
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::ClimbToShip);
    assert!(run(&mut b, FRAME_MS).contains(&BodyEvent::ShipClimbCancelled));
    // A ship resting on the taskbar: nothing to climb.
    let low = IRect::new(600, (FLOOR as i32) - 10, 1096, 1070);
    b.command(BodyCommand::SetShipRect(Some(low)));
    assert_eq!(b.ship_roof(), None);
    b.command(BodyCommand::ClimbToShip);
    assert!(run(&mut b, FRAME_MS).contains(&BodyEvent::ShipClimbCancelled));
    // Free Roam has no floors, so no roof either.
    let mut f = free_body();
    f.command(BodyCommand::SetShipRect(Some(SHIP)));
    assert_eq!(f.ship_roof(), None);
    f.command(BodyCommand::ClimbToShip);
    assert!(run(&mut f, FRAME_MS).contains(&BodyEvent::ShipClimbCancelled));
    assert_eq!(f.active_prop(), None);
}

/// Start a climb and run until the ladder is up and he is on it.
fn mid_climb() -> Body {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::SetShipRect(Some(SHIP)));
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(700.0, FLOOR),
    });
    run(&mut b, 600);
    b.command(BodyCommand::ClimbToShip);
    let t = run_until_event(&mut b, 20_000, |e| *e == BodyEvent::ClimbStarted);
    assert!(t.is_some(), "climbing");
    run(&mut b, 300);
    assert!(b.active_prop().is_some());
    assert!(pos(&b).y < FLOOR - 20.0, "on the ladder");
    b
}

#[test]
fn losing_the_ship_mid_climb_removes_the_ladder_at_once() {
    let mut b = mid_climb();
    b.command(BodyCommand::SetShipRect(None));
    assert_eq!(b.active_prop(), None, "gone before the next frame");
    let frames = trace(&mut b, 4_000);
    assert!(frames[0].events.contains(&BodyEvent::ShipClimbCancelled));
    assert!(frames.iter().all(|f| f.prop.is_none()));
    assert_eq!(pos(&b).y, FLOOR, "fell back to the taskbar");
}

#[test]
fn every_interruption_removes_the_ship_ladder() {
    type Interrupt = fn(&mut Body);
    let cases: [(&str, Interrupt); 4] = [
        ("cancel", |b| b.command(BodyCommand::CancelStunt)),
        ("drag", |b| {
            b.command(BodyCommand::DragStart {
                cursor: Vec2::new(900.0, 700.0),
            })
        }),
        ("free roam", |b| b.set_free_roam(true)),
        ("minimize", |b| b.command(BodyCommand::SetShipRect(None))),
    ];
    for (what, interrupt) in cases {
        let mut b = mid_climb();
        interrupt(&mut b);
        assert_eq!(b.active_prop(), None, "{what}");
        let frames = trace(&mut b, 2_000);
        assert!(
            frames.iter().all(|f| f.prop.is_none()),
            "{what}: stays gone"
        );
        assert!(!b.is_on_ship(), "{what}");
    }
}

#[test]
fn a_moving_ship_retargets_the_climb_or_cancels_it() {
    // Moved up a little (same x): the ladder grows to the new roof.
    let mut b = mid_climb();
    let up = SHIP.offset(IVec2::new(0, -40));
    b.command(BodyCommand::SetShipRect(Some(up)));
    let Some(Prop::Ladder { top_y, .. }) = b.active_prop() else {
        panic!("still climbing");
    };
    assert_eq!(top_y, up.top);
    let t = run_until_event(&mut b, 20_000, |e| *e == BodyEvent::ShipBoarded);
    assert!(t.is_some());
    assert_eq!(pos(&b).y, up.top as f32);
    assert_eq!(b.active_prop(), None);
    // Moved far sideways: the ladder no longer reaches it, so the climb ends.
    let mut b = mid_climb();
    b.command(BodyCommand::SetShipRect(Some(
        SHIP.offset(IVec2::new(700, 0)),
    )));
    assert_eq!(b.active_prop(), None);
    assert!(run(&mut b, FRAME_MS).contains(&BodyEvent::ShipClimbCancelled));
}

#[test]
fn a_thrown_rocky_passes_up_through_the_hull_and_lands_on_top() {
    let mut b = body_on(&[hd()]);
    b.command(BodyCommand::SetShipRect(Some(SHIP)));
    b.command(BodyCommand::Teleport {
        foot: Vec2::new(850.0, FLOOR),
    });
    run(&mut b, 600);
    // Grab him under the ship and fling him straight up through it.
    b.command(BodyCommand::DragStart {
        cursor: Vec2::new(850.0, 980.0),
    });
    for i in 1..=4 {
        b.command(BodyCommand::DragMove {
            cursor: Vec2::new(850.0, 980.0 - 90.0 * i as f32),
        });
        run(&mut b, 16);
    }
    b.command(BodyCommand::DragEnd {
        cursor: Vec2::new(850.0, 620.0),
    });
    let frames = trace(&mut b, 6_000);
    assert!(frames.iter().any(|f| f.pos.y < ROOF), "flew above the roof");
    assert!(
        b.is_on_ship() || pos(&b).y == FLOOR,
        "landed somewhere solid"
    );
}
