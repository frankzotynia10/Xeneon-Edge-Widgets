// Native helper for the Xeneon Edge widgets.
//   edge-native --version
//   edge-native sendkeys <vk> <vk> ...       (decimal virtual-key codes, modifiers first)
//   edge-native smtc [--app-match <names>]   (media bridge; runs until stdin closes)
//   edge-native audio [--bands <N>] [--process-match <names>]   (audio bridge; runs until stdin closes)
//   edge-native deck                         (the Deck's key sender; runs until stdin closes)
//   edge-native mouselock [--width <N>] [--height <N>]   (keeps the mouse off the Edge; runs until stdin closes)
//   edge-native launcher                     (the App launcher's bridge; runs until stdin closes)
//   edge-native sleep --config <sleep.json>  (the cover over the Edge; runs until stdin closes)
//   edge-native teams                        (the Teams meeting bridge; runs until stdin closes)
// sendkeys presses a key combo via SendInput using hardware scan codes, like discord-edge/helper/sendkeys.ps1.
// Exit codes: 0 = sent, 1 = SendInput failed, 2 = bad arguments (nothing is pressed).
// smtc reports the player's state from Windows' media controls and passes commands on to it, like
// apple-music-edge/helper/smtc.ps1. Exit codes: 0 = stdin closed, 1 = could not start, 2 = bad arguments.
// audio writes visualizer bars for what Windows is playing, and reads and sets the players' volume, like
// apple-music-edge/helper/audio.ps1. It runs without a sound device too. Exit codes: as for smtc.
// deck presses hotkeys, types text, sets the system's and the apps' volume, turns the screens off, and reports the
// foreground window and the batteries of wireless mice and keyboards, like edge-dashboard/deck-keys.ps1 with
// battery.cs. It runs without a sound device and without such mice too. Exit codes: as for smtc.
// mouselock keeps the mouse pointer off the screen of that size (2560x720 by default), while touch still works there,
// like edge-dashboard/mouse-lock.ps1. It runs without such a screen too, and waits for one. Exit codes: as for smtc;
// 1 is also for a mouse hook that Windows refuses.
// launcher lists the Start menu's apps, saves their icons, tells which of them are open, and brings one to the front or
// starts it, like launcher-edge/helper/launcher.ps1. Exit codes: as for smtc.
// sleep covers the Edge with a dimmed wallpaper and a faint clock when it is asked to, on stdin or with a hotkey, like
// edge-helper/sleep.ps1. It runs without such a screen and without the file too. Exit codes: as for smtc; 0 is also for
// the line "quit".
// teams reads the buttons of the Microsoft Teams meeting window through UI Automation and presses them, like
// teams-edge/helper/teams-uia.ps1. It runs without Teams too, and waits for a meeting. Exit codes: as for smtc; 0 is
// also for a bridge that ends itself to be started again.

mod audio;
mod battery;
mod deck;
mod failure;
mod hid;
mod json;
mod launcher;
mod log;
mod mouselock;
mod picture;
mod process;
mod sendkeys;
mod sleep;
mod smtc;
mod spectrum;
mod teams;
mod text;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: edge-native --version\n       edge-native sendkeys <vk> <vk> ...   (decimal virtual-key codes 1-254, modifiers first)\n       edge-native smtc [--app-match <names>]   (media bridge; names separated by |, default AppleMusic|iTunes|apple-music-rust)\n       edge-native audio [--bands <1-256>] [--process-match <names>]   (audio bridge; 48 bars and AppleMusic|AMPLibraryAgent|iTunes|apple-music-rust by default)\n       edge-native deck   (the Deck's key sender; takes no arguments)\n       edge-native mouselock [--width <1-65535>] [--height <1-65535>]   (keeps the mouse off the screen of that size; 2560 and 720 by default)\n       edge-native launcher   (the App launcher's bridge; takes no arguments)\n       edge-native sleep --config <file>   (the cover over the Edge; the file is its sleep.json, which may be missing)\n       edge-native teams   (the Teams meeting bridge; takes no arguments)";

#[derive(Debug, PartialEq)]
enum Command {
    Version,
    SendKeys(Vec<u16>),
    /// The names of the players to look for.
    Smtc(Vec<String>),
    /// How many bars, and the names of the players' processes.
    Audio(audio::Options),
    Deck,
    /// The size of the screen to keep the mouse off.
    MouseLock(mouselock::Size),
    Launcher,
    /// Where sleep.json is.
    Sleep(PathBuf),
    /// The name of the process whose windows are looked at.
    Teams(String),
}

/// Writes one line and flushes it. Never panics: println! and eprintln! panic on a failed write (a closed pipe is
/// enough), and with panic = "abort" that would end the process on the spot instead of with its exit code.
fn try_write_line(mut to: impl Write, line: &str) -> io::Result<()> {
    writeln!(to, "{line}")?;
    to.flush()
}

/// Writes one line and ignores a write that fails.
fn write_line(to: impl Write, line: &str) {
    let _ = try_write_line(to, line);
}

/// The arguments as Strings. One that is not valid Unicode is a bad argument; std::env::args would panic on it.
fn unicode_args<I: IntoIterator<Item = OsString>>(args: I) -> Result<Vec<String>, String> {
    args.into_iter()
        .map(|arg| {
            arg.into_string()
                .map_err(|bad| format!("argument {bad:?} is not valid Unicode"))
        })
        .collect()
}

/// Parses the arguments after the program name. Pure: no Win32 calls, nothing is pressed.
fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Command, String> {
    let mut args = args.into_iter();
    match args.next().as_deref() {
        None => Err("missing command".into()),
        Some("--version") => match args.next() {
            None => Ok(Command::Version),
            Some(extra) => Err(format!("unexpected argument \"{extra}\" after --version")),
        },
        Some("sendkeys") => sendkeys::parse_args(args).map(Command::SendKeys),
        Some("smtc") => smtc::parse_args(args).map(Command::Smtc),
        Some("audio") => audio::parse_args(args).map(Command::Audio),
        Some("deck") => deck::parse_args(args).map(|()| Command::Deck),
        Some("mouselock") => mouselock::parse_args(args).map(Command::MouseLock),
        Some("launcher") => launcher::parse_args(args).map(|()| Command::Launcher),
        Some("sleep") => sleep::parse_args(args).map(Command::Sleep),
        Some("teams") => teams::parse_args(args).map(Command::Teams),
        Some(other) => Err(format!("unknown command \"{other}\"")),
    }
}

fn bad_arguments(message: &str) -> ExitCode {
    write_line(io::stderr(), &format!("edge-native: {message}\n{USAGE}"));
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let vks = match unicode_args(std::env::args_os().skip(1)).and_then(parse_args) {
        Ok(Command::Version) => {
            write_line(
                io::stdout(),
                concat!("edge-native ", env!("CARGO_PKG_VERSION")),
            );
            return ExitCode::SUCCESS;
        }
        Ok(Command::SendKeys(vks)) => vks,
        Ok(Command::Smtc(names)) => return smtc::run(&names),
        Ok(Command::Audio(options)) => return audio::run(options),
        Ok(Command::Deck) => return deck::run(),
        Ok(Command::MouseLock(size)) => return mouselock::run(size),
        Ok(Command::Launcher) => return launcher::run(),
        Ok(Command::Sleep(config)) => return sleep::run(config),
        Ok(Command::Teams(process)) => return teams::run(process),
        Err(message) => return bad_arguments(&message),
    };
    // Every key is checked before the first one is pressed.
    let keys = match sendkeys::to_keys(&vks, sendkeys::scan_code) {
        Ok(keys) => keys,
        Err(message) => return bad_arguments(&message),
    };
    if sendkeys::send_combo(&keys) {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

// These tests cover argument handling and the output helper only. Nothing here may call SendInput, press a key,
// talk to a media player, open a sound device, ask a mouse for its battery, set a mouse hook, open an app,
// cover a screen or look at a window of Teams.
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;

    /// A writer whose pipe is gone: every write fails.
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }

    #[test]
    fn write_line_writes_the_line() {
        let mut out = Vec::new();
        write_line(&mut out, "edge-native 1.2.3");
        assert_eq!(out, b"edge-native 1.2.3\n");
    }

    #[test]
    fn a_failed_write_does_not_panic() {
        write_line(Broken, "edge-native: SendInput down failed for 17");
    }

    #[test]
    fn try_write_line_reports_a_failed_write() {
        let mut out = Vec::new();
        assert!(try_write_line(&mut out, r#"{"type":"state","active":false}"#).is_ok());
        assert_eq!(out, b"{\"type\":\"state\",\"active\":false}\n");
        assert!(try_write_line(Broken, r#"{"type":"state","active":false}"#).is_err());
    }

    #[test]
    fn unicode_arguments_pass_through_in_order() {
        let args = ["sendkeys", "17", "80"].map(OsString::from);
        assert_eq!(
            unicode_args(args),
            Ok(vec!["sendkeys".to_string(), "17".into(), "80".into()])
        );
        assert_eq!(unicode_args(Vec::new()), Ok(Vec::new()));
    }

    #[test]
    fn an_argument_that_is_not_unicode_is_a_bad_argument() {
        let lone_surrogate = OsString::from_wide(&[0xD800]);
        for args in [
            vec![OsString::from("sendkeys"), lone_surrogate.clone()],
            vec![
                OsString::from("sendkeys"),
                "17".into(),
                lone_surrogate.clone(),
            ],
            vec![lone_surrogate.clone()],
            vec![OsString::from("--version"), lone_surrogate.clone()],
            vec![
                OsString::from("smtc"),
                "--app-match".into(),
                lone_surrogate.clone(),
            ],
            vec![
                OsString::from("audio"),
                "--process-match".into(),
                lone_surrogate.clone(),
            ],
            vec![
                OsString::from("mouselock"),
                "--width".into(),
                lone_surrogate.clone(),
            ],
            vec![
                OsString::from("sleep"),
                "--config".into(),
                lone_surrogate.clone(),
            ],
            vec![
                OsString::from("teams"),
                "--process".into(),
                lone_surrogate.clone(),
            ],
        ] {
            let parsed = unicode_args(args).and_then(parse_args);
            assert!(
                matches!(&parsed, Err(message) if message.contains("not valid Unicode")),
                "{parsed:?}"
            );
        }
    }

    fn parse(args: &[&str]) -> Result<Command, String> {
        parse_args(args.iter().map(|a| a.to_string()))
    }

    #[test]
    fn version() {
        assert_eq!(parse(&["--version"]), Ok(Command::Version));
    }

    #[test]
    fn version_takes_no_more_arguments() {
        assert!(parse(&["--version", "sendkeys"]).is_err());
    }

    #[test]
    fn sendkeys_keeps_the_keys_in_order() {
        assert_eq!(
            parse(&["sendkeys", "17", "18", "16", "80"]),
            Ok(Command::SendKeys(vec![17, 18, 16, 80]))
        );
    }

    #[test]
    fn sendkeys_takes_the_whole_range() {
        assert_eq!(
            parse(&["sendkeys", "1", "254"]),
            Ok(Command::SendKeys(vec![1, 254]))
        );
    }

    #[test]
    fn no_command() {
        assert!(parse(&[]).is_err());
    }

    #[test]
    fn unknown_command() {
        assert!(parse(&["bogus"]).is_err());
        assert!(parse(&["SENDKEYS", "17"]).is_err());
        assert!(parse(&["17"]).is_err());
        assert!(parse(&["SMTC"]).is_err());
        assert!(parse(&["--app-match", "edge"]).is_err());
        assert!(parse(&["AUDIO"]).is_err());
        assert!(parse(&["--bands", "48"]).is_err());
        assert!(parse(&["DECK"]).is_err());
        assert!(parse(&["deck-keys"]).is_err());
        assert!(parse(&["MouseLock"]).is_err());
        assert!(parse(&["mouse-lock"]).is_err());
        assert!(parse(&["--width", "2560"]).is_err());
        assert!(parse(&["Launcher"]).is_err());
        assert!(parse(&["launch"]).is_err());
        assert!(parse(&["Sleep"]).is_err());
        assert!(parse(&["wake"]).is_err());
        assert!(parse(&["--config", "sleep.json"]).is_err());
        assert!(parse(&["Teams"]).is_err());
        assert!(parse(&["teams-uia"]).is_err());
        assert!(parse(&["--process", "ms-teams"]).is_err());
    }

    #[test]
    fn deck_takes_no_arguments() {
        assert_eq!(parse(&["deck"]), Ok(Command::Deck));
        for bad in [
            &["deck", "K 65"][..],
            &["deck", ""],
            &["deck", "--help"],
            &["deck", "--app-match", "edge"],
            &["deck", "deck"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn launcher_takes_no_arguments() {
        assert_eq!(parse(&["launcher"]), Ok(Command::Launcher));
        for bad in [
            &["launcher", "{\"cmd\":\"apps\"}"][..],
            &["launcher", ""],
            &["launcher", "--help"],
            &["launcher", "apps"],
            &["launcher", "launcher"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn sleep_takes_the_path_of_its_settings() {
        for path in [
            "sleep.json",
            r"C:\Program Files\Edge\sleep.json",
            "--config",
            " ",
        ] {
            assert_eq!(
                parse(&["sleep", "--config", path]),
                Ok(Command::Sleep(path.into()))
            );
        }
    }

    #[test]
    fn sleep_refuses_anything_else() {
        for bad in [
            &["sleep"][..],
            &["sleep", "--config"],
            &["sleep", "--config", ""],
            &["sleep", "sleep.json"],
            &["sleep", "-ConfigPath", "sleep.json"],
            &["sleep", "--Config", "sleep.json"],
            &["sleep", "--config", "sleep.json", "more"],
            &["sleep", "--config", "a.json", "--config", "b.json"],
            &["sleep", "--config=sleep.json"],
            &["sleep", "--help"],
            &["sleep", ""],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn teams_looks_at_teams_by_default() {
        assert_eq!(parse(&["teams"]), Ok(Command::Teams("ms-teams".into())));
    }

    #[test]
    fn teams_takes_the_name_of_another_process_for_the_tests() {
        for name in ["msedge", "MS-Teams", "my app", "--process"] {
            assert_eq!(
                parse(&["teams", "--process", name]),
                Ok(Command::Teams(name.into()))
            );
        }
    }

    #[test]
    fn teams_refuses_anything_else() {
        for bad in [
            &["teams", "mute"][..],
            &["teams", ""],
            &["teams", "--help"],
            &["teams", "--process"],
            &["teams", "--process", ""],
            &["teams", "--process", "msedge", "more"],
            &["teams", "--process", "a", "--process", "b"],
            &["teams", "--Process", "msedge"],
            &["teams", "--process=msedge"],
            &["teams", "teams"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn mouselock_takes_the_size_of_the_screen() {
        let size = |width, height| Ok(Command::MouseLock(mouselock::Size { width, height }));
        assert_eq!(parse(&["mouselock"]), size(2560, 720));
        assert_eq!(
            parse(&["mouselock", "--width", "1920", "--height", "480"]),
            size(1920, 480)
        );
        assert_eq!(
            parse(&["mouselock", "--height", "65535", "--width", "1"]),
            size(1, 65535)
        );
        assert_eq!(parse(&["mouselock", "--width", "1024"]), size(1024, 720));
        assert_eq!(parse(&["mouselock", "--height", "768"]), size(2560, 768));
    }

    #[test]
    fn mouselock_refuses_anything_else() {
        for bad in [
            &["mouselock", "--width"][..],
            &["mouselock", "--height"],
            &["mouselock", "--width", "--height", "720"],
            &["mouselock", "2560", "720"],
            &["mouselock", "--Width", "2560"],
            &["mouselock", "-Width", "2560"],
            &["mouselock", "--width", "2560", "more"],
            &["mouselock", "--width", "2560", "--width", "2560"],
            &["mouselock", "--height", "720", "--height", "720"],
            &["mouselock", "--help"],
            &["mouselock", ""],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        for bad in [
            "",
            " ",
            "0",
            "65536",
            "-1",
            "+720",
            "720.0",
            "720 ",
            "0x2D0",
            "1e3",
            "abc",
            "undefined",
            "99999999999999999999",
        ] {
            for side in ["--width", "--height"] {
                assert!(parse(&["mouselock", side, bad]).is_err(), "{side} {bad:?}");
            }
        }
    }

    #[test]
    fn sendkeys_without_keys() {
        assert!(parse(&["sendkeys"]).is_err());
    }

    #[test]
    fn not_a_number() {
        for bad in ["abc", "", " ", "1x", "0x11", "+17", "-1", "1.5", "17 "] {
            assert!(parse(&["sendkeys", bad]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn out_of_range() {
        for bad in [
            "0",
            "255",
            "256",
            "999",
            "65536",
            "65553",
            "99999999999999999999",
        ] {
            assert!(parse(&["sendkeys", bad]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn one_bad_key_rejects_the_whole_combo() {
        assert!(parse(&["sendkeys", "17", "18", "abc"]).is_err());
        assert!(parse(&["sendkeys", "17", "0", "80"]).is_err());
    }

    fn names(list: &[&str]) -> Command {
        Command::Smtc(list.iter().map(|n| n.to_string()).collect())
    }

    #[test]
    fn smtc_looks_for_the_apple_music_players_by_default() {
        assert_eq!(
            parse(&["smtc"]),
            Ok(names(&["AppleMusic", "iTunes", "apple-music-rust"]))
        );
    }

    #[test]
    fn smtc_takes_the_names_to_look_for() {
        assert_eq!(
            parse(&["smtc", "--app-match", "edge"]),
            Ok(names(&["edge"]))
        );
        assert_eq!(
            parse(&["smtc", "--app-match", "AppleMusic|My Player|foo_bar-2"]),
            Ok(names(&["AppleMusic", "My Player", "foo_bar-2"]))
        );
    }

    #[test]
    fn smtc_refuses_anything_else() {
        for bad in [
            &["smtc", "--bogus"][..],
            &["smtc", "--app-match"],
            &["smtc", "edge"],
            &["smtc", "--app-match", "edge", "more"],
            &["smtc", "--app-match", "a", "--app-match", "b"],
            &["smtc", "--App-Match", "edge"],
            &["smtc", "-AppMatch", "edge"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn smtc_refuses_an_empty_name() {
        // An empty name would be part of every player's ID.
        for bad in ["", "|", "edge|", "|edge", "a||b"] {
            assert!(parse(&["smtc", "--app-match", bad]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn audio_takes_the_bars_and_the_names_to_look_for() {
        let audio = |bands, list: &[&str]| {
            Command::Audio(audio::Options {
                bands,
                names: list.iter().map(|n| n.to_string()).collect(),
            })
        };
        assert_eq!(
            parse(&["audio"]),
            Ok(audio(
                48,
                &[
                    "AppleMusic",
                    "AMPLibraryAgent",
                    "iTunes",
                    "apple-music-rust"
                ]
            ))
        );
        assert_eq!(
            parse(&[
                "audio",
                "--bands",
                "32",
                "--process-match",
                "no-such-player-xyz"
            ]),
            Ok(audio(32, &["no-such-player-xyz"]))
        );
    }

    #[test]
    fn audio_refuses_anything_else() {
        for bad in [
            &["audio", "--bands"][..],
            &["audio", "--bands", "0"],
            &["audio", "--bands", "257"],
            &["audio", "--bands", "many"],
            &["audio", "--process-match"],
            &["audio", "--process-match", ""],
            &["audio", "--process-match", "a||b"],
            &["audio", "--app-match", "edge"],
            &["audio", "48"],
            &["audio", "--bands", "48", "--bands", "48"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
