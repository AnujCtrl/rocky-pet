//! Formatting of `%APPDATA%\RockyPet\crash.log` entries (platform-neutral; the panic hook
//! that writes them is `win::panic`).

/// `2026-12-14T10:07:52Z` for Unix seconds `secs` (proleptic Gregorian, UTC).
pub fn utc_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 -> (year, month, day).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// One crash-log entry (ends with a blank line so entries are easy to tell apart).
pub fn entry(
    secs: u64,
    version: &str,
    thread: &str,
    location: &str,
    message: &str,
    backtrace: &str,
) -> String {
    let mut s = format!(
        "[{}] RockyPet {version} panicked on thread '{thread}' at {location}:\n  {}\n",
        utc_timestamp(secs),
        message.replace('\n', "\n  ")
    );
    let bt = backtrace.trim();
    if !bt.is_empty() && !bt.starts_with("disabled backtrace") {
        s.push_str("  backtrace:\n");
        for line in backtrace.lines().filter(|l| !l.trim().is_empty()) {
            s.push_str("    ");
            s.push_str(line.trim_end());
            s.push('\n');
        }
    }
    s.push('\n');
    s
}

/// True for the panic a Phase 0 `todo!()` stub of rocky-core raises before W1-W3 land.
pub fn is_core_stub(message: &str) -> bool {
    message.starts_with("not yet implemented")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps() {
        assert_eq!(utc_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_timestamp(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc_timestamp(1_765_706_872), "2025-12-14T10:07:52Z");
        assert_eq!(utc_timestamp(1_797_242_872), "2026-12-14T10:07:52Z");
        assert_eq!(utc_timestamp(4_102_444_799), "2099-12-31T23:59:59Z");
    }

    #[test]
    fn entry_layout() {
        let e = entry(
            0,
            "0.1.0",
            "main",
            "src/x.rs:1:2",
            "boom\nsecond",
            "disabled backtrace",
        );
        assert_eq!(
            e,
            "[1970-01-01T00:00:00Z] RockyPet 0.1.0 panicked on thread 'main' at src/x.rs:1:2:\n  boom\n  second\n\n"
        );
        let e = entry(0, "v", "t", "l", "m", "   0: frame\n   1: other  \n");
        assert!(e.ends_with("  backtrace:\n       0: frame\n       1: other\n\n"));
    }

    #[test]
    fn stub_detection() {
        assert!(is_core_stub("not yet implemented: W2: to_win32_hotkey"));
        assert!(!is_core_stub("index out of bounds"));
    }
}
