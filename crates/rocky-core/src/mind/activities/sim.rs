//! The small sciences behind the activities: base-six time, falling dominoes, bowling pins
//! and parking precision. Plain numbers in, plain numbers out.

use std::f32::consts::FRAC_PI_2;

use fastrand::Rng;

use crate::geom::{IRect, Vec2};

// --------------------------------------------------------------------------------------
// Base six
// --------------------------------------------------------------------------------------

/// `n` in base six (Eridians have three fingers on a hand), zero-padded to `width` digits.
pub fn base6(n: u32, width: usize) -> String {
    let mut digits = Vec::new();
    let mut n = n;
    loop {
        digits.push(char::from(b'0' + (n % 6) as u8));
        n /= 6;
        if n == 0 {
            break;
        }
    }
    while digits.len() < width {
        digits.push('0');
    }
    digits.iter().rev().collect()
}

/// `(hour, minute)` of the day at `now_ms` (Unix ms), `utc_offset_min` minutes east of UTC.
pub fn time_of_day(now_ms: u64, utc_offset_min: i32) -> (u32, u32) {
    let local_min = (now_ms / 60_000) as i64 + i64::from(utc_offset_min);
    let of_day = local_min.rem_euclid(24 * 60) as u32;
    (of_day / 60, of_day % 60)
}

/// The clock on Rocky's plate: `HH:MMM` in base six. 23:59 is `35:135`, so the minutes
/// need three digits.
pub fn base_six_clock(now_ms: u64, utc_offset_min: i32) -> String {
    let (h, m) = time_of_day(now_ms, utc_offset_min);
    format!("{}:{}", base6(h, 2), base6(m, 3))
}

/// 23:00 to 04:59.
pub fn is_late_night(now_ms: u64, utc_offset_min: i32) -> bool {
    let (h, _) = time_of_day(now_ms, utc_offset_min);
    !(5..23).contains(&h)
}

// --------------------------------------------------------------------------------------
// Parking
// --------------------------------------------------------------------------------------

/// Rocky's invisible parking lanes are this far apart (px), counted from the left edge of
/// the work area.
pub const PARKING_LANE_PX: i32 = 40;

/// How many px the hull's left edge is off the nearest parking lane (0..=20).
pub fn landing_precision(hull: IRect, work: IRect) -> i32 {
    let off = (hull.left - work.left).rem_euclid(PARKING_LANE_PX);
    off.min(PARKING_LANE_PX - off)
}

/// `true` when the nearest lane is to the right of the hull's left edge.
pub fn lane_is_right(hull: IRect, work: IRect) -> bool {
    (hull.left - work.left).rem_euclid(PARKING_LANE_PX) * 2 > PARKING_LANE_PX
}

// --------------------------------------------------------------------------------------
// Dominoes
// --------------------------------------------------------------------------------------

pub const DOMINO_W_1X: f32 = 4.0;
pub const DOMINO_H_1X: f32 = 16.0;
/// Distance between the same edge of two neighbours.
pub const DOMINO_GAP_1X: f32 = 10.0;
/// A fallen domino leans on the next one at about this angle.
const LEAN: f32 = 1.25;

/// A row of standing dominoes, tipped at the first one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DominoChain {
    /// Lean of each domino, radians.
    pub tilt: Vec<f32>,
    speed: Vec<f32>,
    tipped: bool,
    rung: bool,
}

impl DominoChain {
    pub fn len(&self) -> usize {
        self.tilt.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tilt.is_empty()
    }

    /// Stand one more domino at the end.
    pub fn push(&mut self) {
        self.tilt.push(0.0);
        self.speed.push(0.0);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// A gentle push on the first domino.
    pub fn tip(&mut self) {
        if let Some(v) = self.speed.first_mut()
            && !self.tipped
        {
            *v = 0.9;
            self.tipped = true;
        }
    }

    pub fn is_tipped(&self) -> bool {
        self.tipped
    }

    /// The last domino reached the bell.
    pub fn has_rung(&self) -> bool {
        self.rung
    }

    /// Advance `dt` seconds. Returns `true` at the moment the last domino hits the bell.
    ///
    /// A falling domino accelerates with its lean; when its top edge reaches the neighbour
    /// (`H sin(tilt) >= GAP - W`) it passes its speed on.
    pub fn step(&mut self, dt: f32) -> bool {
        let contact = ((DOMINO_GAP_1X - DOMINO_W_1X) / DOMINO_H_1X).asin();
        let n = self.tilt.len();
        let mut rang = false;
        for i in 0..n {
            if self.speed[i] <= 0.0 {
                continue;
            }
            let last = i + 1 == n;
            let limit = if last { FRAC_PI_2 } else { LEAN };
            self.speed[i] += 24.0 * dt * (0.35 + self.tilt[i].sin());
            let before = self.tilt[i];
            self.tilt[i] = (before + self.speed[i] * dt).min(limit);
            if before < contact && self.tilt[i] >= contact {
                if last {
                    self.rung = true;
                    rang = true;
                } else if self.speed[i + 1] <= 0.0 {
                    self.speed[i + 1] = (self.speed[i] * 0.8).max(0.9);
                }
            }
            if self.tilt[i] >= limit {
                self.speed[i] = 0.0;
            }
        }
        rang
    }

    /// Everything that was going to fall has fallen.
    pub fn is_settled(&self) -> bool {
        self.tipped && self.speed.iter().all(|&v| v <= 0.0)
    }

    /// How many lie down.
    pub fn fallen(&self) -> usize {
        self.tilt.iter().filter(|&&t| t > 1.0).count()
    }
}

// --------------------------------------------------------------------------------------
// Pins
// --------------------------------------------------------------------------------------

/// Six pins. Base six! Perfect game!
pub const PINS: usize = 6;
pub const PIN_H_1X: f32 = 18.0;
const PIN_GRAVITY_1X: f32 = 700.0;
/// `(distance down the lane, depth)` of each pin in the triangle, 1x px.
const PIN_SPOTS: [(f32, f32); PINS] = [
    (0.0, 0.0),
    (13.0, 3.0),
    (14.0, -1.0),
    (26.0, 5.0),
    (27.0, 1.0),
    (28.0, -2.0),
];

/// A pin as a rigid little stick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PinBody {
    /// Its foot.
    pub pos: Vec2,
    pub vel: Vec2,
    pub angle: f32,
    pub spin: f32,
    pub standing: bool,
    /// The row it stands on (deeper rows are a little higher on screen).
    floor: f32,
    /// A ball slower than this (1x px/s) only makes it wobble.
    stubborn: f32,
    asleep: bool,
}

/// The six pins at the end of the lane.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PinDeck {
    pub pins: Vec<PinBody>,
    scale: f32,
}

impl PinDeck {
    /// An empty deck; stand pins with [`PinDeck::stand`].
    pub fn new(scale: f32) -> Self {
        Self {
            pins: Vec::new(),
            scale,
        }
    }

    /// Stand the next pin of a triangle whose tip is at `x`, pointing against `dir` (the
    /// way the ball rolls). False once all six stand.
    pub fn stand(&mut self, x: f32, dir: f32, floor: f32, rng: &mut Rng) -> bool {
        let Some(&(along, depth)) = PIN_SPOTS.get(self.pins.len()) else {
            return false;
        };
        let floor = floor - depth.max(0.0) * self.scale;
        self.pins.push(PinBody {
            pos: Vec2::new(x + dir * along * self.scale, floor),
            standing: true,
            floor,
            // Most go down to any honest roll; a stubborn one needs a real fling.
            stubborn: if rng.f32() < 0.1 { 290.0 } else { 60.0 },
            ..PinBody::default()
        });
        true
    }

    pub fn down(&self) -> usize {
        self.pins.iter().filter(|p| !p.standing).count()
    }

    pub fn is_settled(&self) -> bool {
        self.pins.iter().all(|p| p.standing || p.asleep)
    }

    /// Advance `dt` seconds with the ball (`x` of its centre, radius, velocity along the
    /// floor, all px) rolling through. Returns how many pins went down.
    pub fn step(&mut self, dt: f32, ball: Option<(f32, f32, f32)>, rng: &mut Rng) -> usize {
        let before = self.down();
        let s = self.scale;
        if let Some((x, radius, vx)) = ball {
            // Where the round ball meets a pin of this height.
            let h = PIN_H_1X * s * 0.7;
            let reach = (radius * radius - (radius - h).max(0.0).powi(2)).sqrt();
            for p in self.pins.iter_mut().filter(|p| p.standing) {
                if (p.pos.x - x).abs() <= reach && vx.abs() >= p.stubborn * s {
                    let lift = 110.0 + 130.0 * rng.f32();
                    let push = vx * (0.65 + 0.35 * rng.f32());
                    knock(p, Vec2::new(push, -lift * s), 6.0 + 6.0 * rng.f32());
                }
            }
        }
        // Flying pins take standing neighbours with them.
        for i in 0..self.pins.len() {
            let a = self.pins[i];
            if a.standing || a.asleep || a.vel.x.abs() < 40.0 * s {
                continue;
            }
            for j in 0..self.pins.len() {
                let b = self.pins[j];
                if b.standing && (a.pos.x - b.pos.x).abs() < 6.0 * s && b.pos.y - a.pos.y < 14.0 * s
                {
                    let push = Vec2::new(a.vel.x * 0.6, -90.0 * s);
                    knock(&mut self.pins[j], push, 7.0);
                    self.pins[i].vel.x *= 0.6;
                }
            }
        }
        for p in self.pins.iter_mut().filter(|p| !p.standing && !p.asleep) {
            p.vel.y += PIN_GRAVITY_1X * s * dt;
            p.pos += p.vel * dt;
            p.angle += p.spin * dt;
            if p.pos.y >= p.floor && p.vel.y > 0.0 {
                p.pos.y = p.floor;
                p.vel.x *= 0.55;
                p.spin *= 0.4;
                if p.vel.y > 90.0 * s {
                    p.vel.y *= -0.35;
                } else {
                    // It rolls to rest on its side.
                    p.vel = Vec2::ZERO;
                    p.spin = 0.0;
                    let side = if p.angle.sin() < 0.0 { -1.0 } else { 1.0 };
                    p.angle = side * FRAC_PI_2;
                    p.asleep = true;
                }
            }
        }
        self.down() - before
    }
}

fn knock(p: &mut PinBody, vel: Vec2, spin: f32) {
    p.standing = false;
    p.asleep = false;
    p.vel = vel;
    p.spin = spin * vel.x.signum();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_six_digits() {
        assert_eq!(base6(0, 1), "0");
        assert_eq!(base6(5, 1), "5");
        assert_eq!(base6(6, 1), "10");
        assert_eq!(base6(35, 2), "55");
        assert_eq!(base6(36, 2), "100");
        assert_eq!(base6(59, 3), "135");
        assert_eq!(base6(7, 3), "011");
        for n in 0..2_000 {
            assert_eq!(u32::from_str_radix(&base6(n, 1), 6), Ok(n));
        }
    }

    #[test]
    fn a_tipped_chain_falls_in_order_and_rings_once() {
        let mut chain = DominoChain::default();
        for _ in 0..10 {
            chain.push();
        }
        assert!(!chain.step(0.1), "nothing moves untouched");
        assert_eq!(chain.fallen(), 0);
        chain.tip();
        let (mut rings, mut ms) = (0, 0);
        while !chain.is_settled() {
            rings += usize::from(chain.step(1.0 / 240.0));
            ms += 4;
            assert!(ms < 20_000, "the cascade dies out");
            for pair in chain.tilt.windows(2) {
                assert!(pair[0] >= pair[1] - 0.35, "in order: {:?}", chain.tilt);
            }
        }
        assert_eq!(rings, 1);
        assert_eq!(chain.fallen(), 10);
        assert!((800..6_000).contains(&ms), "a watchable cascade: {ms} ms");
    }

    #[test]
    fn precision_is_the_distance_to_the_nearest_lane() {
        let work = IRect::new(0, 0, 1920, 1032);
        let hull = |x| IRect::from_xywh(x, 200, 640, 400);
        assert_eq!(landing_precision(hull(400), work), 0);
        assert_eq!(landing_precision(hull(403), work), 3);
        assert_eq!(landing_precision(hull(397), work), 3);
        assert_eq!(landing_precision(hull(420), work), 20);
        assert_eq!(landing_precision(hull(-3), work), 3);
        assert!(lane_is_right(hull(397), work) && !lane_is_right(hull(403), work));
    }
}
