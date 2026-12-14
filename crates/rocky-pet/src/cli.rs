//! Command-line flags of `RockyPet.exe` (platform-neutral, unit-tested on Linux).

/// What the user asked for on the command line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opts {
    /// `--version`: print the version and exit.
    pub version: bool,
    /// `--help` / `-h` / `/?`: print [`USAGE`] and exit.
    pub help: bool,
    /// `--selftest`: probe every OS surface and core subsystem, print a report, exit 0/1.
    pub selftest: bool,
    /// `--selftest-probe <name>`: one crash-isolated probe (spawned by `--selftest`).
    pub probe: Option<String>,
    /// `--autostart`: launched by the `HKCU\...\Run` entry at sign-in.
    pub autostart: bool,
    /// Anything else (reported, otherwise ignored, so an old Run entry never breaks).
    pub unknown: Vec<String>,
}

impl Opts {
    /// True when the run is a console-style one-shot (it prints and exits, no UI).
    pub fn is_report(&self) -> bool {
        self.version || self.help || self.selftest || self.probe.is_some()
    }
}

/// Parse the arguments after the program name.
pub fn parse<I, S>(args: I) -> Opts
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut opts = Opts::default();
    let mut args = args.into_iter().map(Into::into);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" | "-V" => opts.version = true,
            "--help" | "-h" | "/?" => opts.help = true,
            "--selftest" => opts.selftest = true,
            "--autostart" => opts.autostart = true,
            "--selftest-probe" => match args.next() {
                Some(name) => opts.probe = Some(name),
                None => opts.unknown.push(arg),
            },
            other => match other.strip_prefix("--selftest-probe=") {
                Some(name) => opts.probe = Some(name.to_owned()),
                None => opts.unknown.push(arg),
            },
        }
    }
    opts
}

/// `--help` text.
pub const USAGE: &str = "\
RockyPet - Rocky from Project Hail Mary as a tiny native Windows desktop pet.

Usage: RockyPet.exe [--autostart] [--selftest] [--version] [--help]

  --autostart   Started by the \"Launch on startup\" entry at sign-in.
  --selftest    Probe windows, rendering, audio, tray, hotkey and the core,
                print a report and exit (0 = healthy).
  --version     Print the version.
  --help        Print this help.

Settings and state live in %APPDATA%\\RockyPet\\ (settings.json, state.json,
crash.log). A second launch brings the running Rocky back instead.";

/// The `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value for `exe`: the path is
/// always quoted (it usually contains spaces) and followed by `--autostart`.
pub fn autostart_command(exe: &str) -> String {
    format!("\"{}\" --autostart", exe.trim_matches('"'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_args_start_the_pet() {
        let o = parse(Vec::<String>::new());
        assert_eq!(o, Opts::default());
        assert!(!o.is_report());
    }

    #[test]
    fn flags_are_recognised() {
        let o = parse(["--autostart", "--selftest", "--version", "-h"]);
        assert!(o.autostart && o.selftest && o.version && o.help);
        assert!(o.unknown.is_empty());
        assert!(o.is_report());
        assert!(parse(["/?"]).help);
        assert!(parse(["-V"]).version);
    }

    #[test]
    fn probe_takes_a_name_in_both_spellings() {
        assert_eq!(
            parse(["--selftest-probe", "bubble"]).probe.as_deref(),
            Some("bubble")
        );
        assert_eq!(
            parse(["--selftest-probe=panel"]).probe.as_deref(),
            Some("panel")
        );
        let dangling = parse(["--selftest-probe"]);
        assert_eq!(dangling.probe, None);
        assert_eq!(dangling.unknown, ["--selftest-probe"]);
        assert!(parse(["--selftest-probe=x"]).is_report());
    }

    #[test]
    fn unknown_args_are_kept_not_fatal() {
        let o = parse(["--autostart", "--minimized", "foo"]);
        assert!(o.autostart);
        assert_eq!(o.unknown, ["--minimized", "foo"]);
        assert!(!o.is_report());
    }

    #[test]
    fn autostart_command_quotes_the_path() {
        assert_eq!(
            autostart_command(r"C:\Users\A B\AppData\Local\Programs\RockyPet\RockyPet.exe"),
            r#""C:\Users\A B\AppData\Local\Programs\RockyPet\RockyPet.exe" --autostart"#
        );
        // Already-quoted input is not double-quoted.
        assert_eq!(
            autostart_command(r#""C:\x.exe""#),
            r#""C:\x.exe" --autostart"#
        );
    }

    #[test]
    fn usage_mentions_every_flag() {
        for flag in ["--autostart", "--selftest", "--version", "--help"] {
            assert!(USAGE.contains(flag), "{flag}");
        }
    }
}
