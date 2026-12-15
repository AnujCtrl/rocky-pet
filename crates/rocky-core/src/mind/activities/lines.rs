//! What Rocky says during his activities.

use super::{CarriedItem, Catch, base6};

pub const CRAWL_KNOCK: &str = "Hollow! Suspicious! Rocky investigate.";
pub const CRAWL_MUFFLED: [&str; 3] = [
    "(muffled) So many wire! Good wire!",
    "(muffled) Who install this, question?",
    "(muffled) Warm in here. Like home! Little bit.",
];
pub const CRAWL_COMING: &str = "(muffled) Coming! Coming!";
pub const CRAWL_DONE: &str = "Hatch sealed. Zero mess. Good taskbar!";
pub const CRAWL_POKE: &str = "Hehe! Rocky is mole! Amaze!";

pub const DOMINO_START: &str = "Rocky line up dominoes. Very precise. Very science.";
pub const DOMINO_READY: &str = "Ready... steady... science!";
pub const DOMINO_BREAK: &str = "Ding! Break time! Good good good!";
pub const DOMINO_DING: &str = "Ding! Chain reaction! Amaze!";

pub const CONTACT_HELLO: &str = "Unknown life form! Small. Pointy. Hello, question?";
pub const CONTACT_GIFT: &str = "Wait wait. Rocky have thing for you.";
pub const CONTACT_MIMIC: &str = "You move. Rocky move. Is conversation!";
pub const CONTACT_TOSS: &str = "For you! Open! Open open open!";
pub const CONTACT_OPENED: &str = "Is you. Is me. Both pointy. Friend!";
pub const CONTACT_SELF_OPEN: &str = "Rocky open for you! Look: is you, is me. Friend!";
pub const CONTACT_TIDY: &str = "Rocky keep capsule. Can use again!";

pub const BOWL_BALL: &str = "Is not hamster ball! Is pressure vessel!";
pub const BOWL_PERFECT: &str = "Six pins! Base six! Perfect game!";
pub const BOWL_FIVE: &str = "Five pins! One is stubborn. Rocky respect.";
pub const BOWL_MISS: &str = "Missed, question? No. Rocky was measuring.";

pub const LUNCH_START: &str = "Lunch time. You not look, please.";
pub const LUNCH_MUNCH: [&str; 3] = [
    "(muffled) Crunch. Crunch crunch.",
    "(muffled) Mmm. Good rock. Vintage.",
    "(muffled) Is private! Is very private!",
];
/// The human peeked.
pub const LUNCH_SCANDAL: &str = "HUMAN!! NO WATCH EAT!! BAD BAD BAD!!";
pub const LUNCH_POLITE: &str = "Lunch complete. Human very polite!";
pub const LUNCH_PEEKED: &str = "Lunch complete. You saw NOTHING.";

pub const CLOCK_WRONG: &str = "Clock only has TEN numbers. Who build this, question?";
pub const CLOCK_FIXED: &str = "Rocky fix. Now is base six! Easy!";
pub const CLOCK_PEEL: &str = "Human look confused. Okay okay. Rocky put back.";
pub const CLOCK_DONE: &str = "Ten finger clock. Very cute.";

pub const JAM_START: &str = "Five limbs. Five drums. Stand back.";
pub const JAM_ECHO: &str = "Your song, plus harmony! No charge.";
pub const JAM_BAND: &str = "We are band now. Amaze!";
pub const JAM_BOW: &str = "Thank you. Rocky is here all week. All year. Forever.";

pub const SONAR_START: &str = "Shh. Rocky look.";
pub const SONAR_HEART: &str = "Rocky hear your heart from here. Is good pump!";
pub const SONAR_DONE: &str = "Map complete. No predator. Safe for human!";
/// What the echoes come back from.
pub const SONAR_LABELS: [&str; 3] = ["WARM HUMAN", "LOUD RECTANGLE", "HEARTBEAT: 72 BPM"];

pub const FISH_START: &str = "Rocky go fishing. Shh.";
pub const FISH_CAST: &str = "Chain away!";
pub const FISH_BITE: &str = "Something! Something! SOMETHING!";
pub const FISH_DONE: &str = "Good fishing! Chain all coiled.";

pub const HULL_START: &str = "Five loose bolts. One for each hand!";
pub const HULL_BOLTS: [&str; 5] = [
    "Tight tight tight!",
    "Good bolt!",
    "Zero-G! Best G!",
    "This one squeak. Not anymore!",
    "Last one! Righty tighty!",
];
pub const HULL_SPIN: &str = "Wheee!";
pub const HULL_DONE: &str = "All tight! Ship happy! Rocky happy!";

pub const VALET_START: &str = "Ship move! Wait wait, Rocky get parking wands!";
pub const VALET_LEFT: &str = "Left! LEFT!";
pub const VALET_RIGHT: &str = "Right! RIGHT!";
pub const VALET_STOP: &str = "Slow. SLOW. Slooooow. Stop!";
pub const VALET_MEASURE: &str = "Hold still. Rocky measure.";

pub const WATCH_START: &str = "Human is resting. Rocky watch.";
pub const WATCH_SETTLED: &str = "Blanket. Lantern. Cozy. Rocky guard this spot.";
pub const WATCH_SHOO: [&str; 3] = [
    "Not now, spark.",
    "This one is guarded.",
    "Shoo shoo. Human is recharging.",
];

/// What he says about a souvenir from inside the taskbar.
pub fn souvenir(item: CarriedItem) -> &'static str {
    match item {
        CarriedItem::Screw => "One screw! Is spare. Probably spare.",
        CarriedItem::Sock => "Found sock! How sock get inside computer, question?",
        CarriedItem::Cookie => "Cookie. Very old. Rocky keep for science.",
        CarriedItem::LostPixel => "Found your dead pixel! Is alive again!",
        CarriedItem::DustBunny => "Soft gray animal! Rocky name it Dust.",
        _ => "Look what Rocky find!",
    }
}

pub fn bowling_score(down: usize) -> String {
    match down {
        6 => BOWL_PERFECT.to_owned(),
        5 => BOWL_FIVE.to_owned(),
        0 => BOWL_MISS.to_owned(),
        n => format!("{n} pins! Rest are very brave pins!"),
    }
}

pub fn catch(c: Catch) -> &'static str {
    match c {
        Catch::Wrench => "Tiny wrench! Rocky look for this for YEARS!",
        Catch::LostPixel => "One pixel! Fresh! Somebody miss this.",
        Catch::Astrophage => "Astrophage! Best fish!",
        Catch::Cursor => "BIG one! BIG ONE! ...Oh. Is you. Hello! Rocky put you back.",
    }
}

/// The valet grades the landing.
pub fn landing(precision_px: i32) -> String {
    let verdict = match precision_px {
        ..=5 => "Amaze!",
        6..=12 => "Good good!",
        _ => "Very creative parking!",
    };
    format!("Landing precision: {precision_px} px! {verdict}")
}

/// The night watch's shift report.
pub fn watch_report(sparks: u32, seconds: u32) -> String {
    let news = match sparks {
        0 => "Nothing happen. Very good nothing!".to_owned(),
        1 => "Rocky shoo one spark. You rest very good!".to_owned(),
        n => format!("Rocky shoo {n} sparks. You rest very good!"),
    };
    format!(
        "You back! {news}\nWatch was {seconds} second. In base six, {}. Best watch!",
        base6(seconds, 1)
    )
}
