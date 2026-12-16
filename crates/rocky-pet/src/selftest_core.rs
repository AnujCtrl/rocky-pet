//! `--selftest` report model and the headless rocky-core checks shared by the Windows
//! selftest and the Linux build (platform-neutral).

use std::fmt::Write as _;
use std::time::Instant;

use rocky_core::gfx::{render_rocky, render_rocky_fx, render_rocky_glow};
use rocky_core::{
    AnimClock, AnimKey, AnimState, Canvas, IRect, Input, Mixer, Monitor, Output, PersistedState,
    Pet, Settings, Sprites,
};

use crate::release::VERSION;

/// Process exit code of a probe that hit a Phase 0 `todo!()` stub of rocky-core.
pub const EXIT_CORE_STUB: i32 = 77;

/// The outcome of one probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Ok,
    /// Worked, but something optional is missing (no audio device, no tray, ...).
    Warn,
    /// Not run: the rocky-core piece it needs is still a Phase 0 stub.
    Skip,
    Fail,
}

impl Status {
    pub const fn label(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Skip => "skip",
            Status::Fail => "FAIL",
        }
    }
}

/// One line of the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
}

/// The whole `--selftest` report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub checks: Vec<Check>,
}

impl Report {
    pub fn push(&mut self, name: &str, status: Status, detail: impl Into<String>) {
        self.checks.push(Check {
            name: name.to_owned(),
            status,
            detail: detail.into(),
        });
    }

    pub fn ok(&mut self, name: &str, detail: impl Into<String>) {
        self.push(name, Status::Ok, detail);
    }

    /// `Ok` when `pass`, else `Fail`.
    pub fn require(&mut self, name: &str, pass: bool, detail: impl Into<String>) {
        self.push(name, if pass { Status::Ok } else { Status::Fail }, detail);
    }

    /// `Ok` when `pass`, else `Warn`.
    pub fn prefer(&mut self, name: &str, pass: bool, detail: impl Into<String>) {
        self.push(name, if pass { Status::Ok } else { Status::Warn }, detail);
    }

    pub fn failed(&self) -> bool {
        self.checks.iter().any(|c| c.status == Status::Fail)
    }

    /// 0 when nothing failed, else 1.
    pub fn exit_code(&self) -> i32 {
        i32::from(self.failed())
    }

    pub fn count(&self, status: Status) -> usize {
        self.checks.iter().filter(|c| c.status == status).count()
    }

    /// `selftest: <name> <status> <detail>` lines plus a summary line.
    pub fn render(&self) -> String {
        let width = self.checks.iter().map(|c| c.name.len()).max().unwrap_or(0);
        let mut s = String::new();
        for c in &self.checks {
            let _ = writeln!(
                s,
                "selftest: {:<width$} {:<4} {}",
                c.name,
                c.status.label(),
                c.detail
            );
        }
        let _ = writeln!(
            s,
            "selftest: RockyPet {VERSION} {} (ok={} warn={} skip={} fail={})",
            if self.failed() { "FAILED" } else { "PASSED" },
            self.count(Status::Ok),
            self.count(Status::Warn),
            self.count(Status::Skip),
            self.count(Status::Fail),
        );
        s
    }
}

/// Headless rocky-core checks: a `Pet` session on one monitor, the sprite decode, Rocky's
/// blit at 2x, the mixer and the settings / state JSON. Uses only APIs that are real in
/// Phase 0, so it passes before and after W1-W3 merge.
pub fn core_checks(report: &mut Report) {
    let t0 = Instant::now();
    let sprites = Sprites::load();
    let decode_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let frames: u32 = AnimState::WITH_SHEET
        .iter()
        .map(|&s| sprites.frame_count(s))
        .sum();
    report.require(
        "core.sprites",
        frames > 0,
        format!("frames={frames} decode_ms={decode_ms:.1}"),
    );

    let mut pet = Pet::new(Settings::default(), PersistedState::default(), 1);
    let mut out = Vec::new();
    let monitor = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96);
    pet.handle(Input::MonitorsChanged(vec![monitor]), &mut out);
    let ticks = 3u64;
    for i in 0..ticks {
        pet.handle(
            Input::Tick {
                dt_ms: 33,
                now_ms: 1_765_000_000_000 + i * 33,
            },
            &mut out,
        );
    }
    let moves = out
        .iter()
        .filter(|o| matches!(o, Output::MoveAndRender { .. }))
        .count();
    report.require(
        "core.pet",
        moves as u64 == ticks,
        format!(
            "ticks={ticks} outputs={} move_and_render={moves}",
            out.len()
        ),
    );

    let (mut canvas, mut clock, mut drawn) = (Canvas::default(), AnimClock::new(), 0);
    for (i, o) in out.iter().enumerate() {
        if let Output::MoveAndRender { anim, .. } = o {
            let step = clock.tick(*anim, i as u64 * 33);
            render_rocky(sprites.frame(*anim, step), 2, &mut canvas);
            drawn += 1;
        }
    }
    let corner_clear = canvas.alpha(0, 0) == 0;
    report.require(
        "core.render",
        drawn > 0 && canvas.w > 0 && corner_clear,
        format!(
            "frames_drawn={drawn} canvas={}x{} corner_alpha0={corner_clear}",
            canvas.w, canvas.h
        ),
    );

    sparkle_check(report, &sprites);

    let mut mixer = Mixer::new();
    mixer.set_master(0.5);
    let mut block = [1i16; 1024];
    let playing = mixer.render(&mut block);
    report.ok(
        "core.mixer",
        format!("master={} playing={playing}", mixer.master()),
    );

    let settings = Settings::default();
    let json = settings.to_json_pretty();
    let state_json = PersistedState::default().to_json_pretty();
    report.require(
        "core.json",
        Settings::from_json_lossy(&json) == settings
            && PersistedState::from_json_lossy(&state_json) == PersistedState::default(),
        format!(
            "settings_bytes={} state_bytes={}",
            json.len(),
            state_json.len()
        ),
    );
}

/// The warm-petting sparkles (`render_rocky_fx`): at heat 0.75 they light pixels around
/// Rocky at every phase of their twinkle, never touch Rocky himself, and at 0 the render is
/// exactly the plain one.
fn sparkle_check(report: &mut Report, sprites: &Sprites) {
    let frame = sprites.frame(AnimKey::default(), 0);
    let scale = 2;
    let (mut plain, mut lit) = (Canvas::default(), Canvas::default());
    render_rocky_glow(frame, scale, false, &mut plain);
    let mut per_phase = Vec::new();
    let mut body_untouched = true;
    for phase_ms in [0u64, 150, 300, 450, 600, 750] {
        render_rocky_fx(frame, scale, false, 0.75, phase_ms, &mut lit);
        let mut sparkle_px = 0;
        for (a, b) in lit
            .px
            .as_chunks::<4>()
            .0
            .iter()
            .zip(plain.px.as_chunks::<4>().0)
        {
            if a != b {
                sparkle_px += 1;
                body_untouched &= b[3] == 0;
            }
        }
        per_phase.push(sparkle_px);
    }
    render_rocky_fx(frame, scale, false, 0.0, 300, &mut lit);
    let off_is_plain = lit == plain;
    let min = per_phase.iter().copied().min().unwrap_or(0);
    report.require(
        "core.sparkle",
        min > 0 && body_untouched && off_is_plain,
        format!(
            "render_rocky_fx(sparkle=0.75) px_per_phase={per_phase:?} body_untouched={body_untouched} off_is_plain={off_is_plain}"
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_statuses_and_exit_code() {
        let mut r = Report::default();
        r.ok("a", "fine");
        r.prefer("b", false, "no device");
        r.push("c", Status::Skip, "core stub");
        assert!(!r.failed());
        assert_eq!(r.exit_code(), 0);
        r.require("d", false, "broken");
        assert!(r.failed());
        assert_eq!(r.exit_code(), 1);
        assert_eq!(
            (
                r.count(Status::Ok),
                r.count(Status::Warn),
                r.count(Status::Skip),
                r.count(Status::Fail)
            ),
            (1, 1, 1, 1)
        );
        let text = r.render();
        assert!(text.contains("selftest: a ok   fine\n"), "{text}");
        assert!(text.contains("selftest: d FAIL broken\n"), "{text}");
        assert!(
            text.trim_end()
                .ends_with("FAILED (ok=1 warn=1 skip=1 fail=1)")
        );
    }

    #[test]
    fn core_checks_pass_on_the_phase0_contracts() {
        let mut r = Report::default();
        core_checks(&mut r);
        assert!(!r.failed(), "{}", r.render());
        let names: Vec<_> = r.checks.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "core.sprites",
                "core.pet",
                "core.render",
                "core.sparkle",
                "core.mixer",
                "core.json"
            ]
        );
    }
}
