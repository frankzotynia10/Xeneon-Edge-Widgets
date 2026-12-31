// Native helper for the Xeneon Edge widgets.
//   edge-native --version
//   edge-native sendkeys <vk> <vk> ...   (decimal virtual-key codes, modifiers first)
// sendkeys presses a key combo via SendInput using hardware scan codes, like discord-edge/helper/sendkeys.ps1.
// Exit codes: 0 = sent, 1 = SendInput failed, 2 = bad arguments (nothing is pressed).

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;
use std::thread::sleep;
use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC, VIRTUAL_KEY,
};

const USAGE: &str = "usage: edge-native --version\n       edge-native sendkeys <vk> <vk> ...   (decimal virtual-key codes 1-254, modifiers first)";

const KEY_GAP: Duration = Duration::from_millis(15);
const HOLD: Duration = Duration::from_millis(60);

#[derive(Debug, PartialEq)]
enum Command {
    Version,
    SendKeys(Vec<u16>),
}

/// A key to press: its virtual-key code and the hardware scan code that is sent for it.
#[derive(Debug, PartialEq, Clone, Copy)]
struct Key {
    vk: u16,
    scan: u16,
}

/// Writes one line and ignores a write that fails. println! and eprintln! panic on a failed write (a closed
/// pipe is enough), and with panic = "abort" that would end the process on the spot instead of with its exit code.
fn write_line(mut to: impl Write, line: &str) {
    let _ = writeln!(to, "{line}");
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
        Some("sendkeys") => {
            let vks = args
                .map(|a| parse_vk(&a))
                .collect::<Result<Vec<u16>, String>>()?;
            if vks.is_empty() {
                return Err("sendkeys needs at least one key".into());
            }
            Ok(Command::SendKeys(vks))
        }
        Some(other) => Err(format!("unknown command \"{other}\"")),
    }
}

fn parse_vk(arg: &str) -> Result<u16, String> {
    // Digits only: u16::from_str would also take a leading "+".
    if arg.is_empty() || !arg.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("\"{arg}\" is not a decimal virtual-key code"));
    }
    match arg.parse::<u16>() {
        Ok(vk @ 1..=254) => Ok(vk),
        _ => Err(format!("virtual-key code {arg} is out of range (1-254)")),
    }
}

/// Looks up every key's scan code with `map` (MapVirtualKeyW outside the tests). A key without one is a bad argument.
fn to_keys(vks: &[u16], map: impl Fn(u16) -> u16) -> Result<Vec<Key>, String> {
    vks.iter()
        .map(|&vk| match map(vk) {
            0 => Err(format!(
                "virtual-key code {vk} has no scan code on this keyboard"
            )),
            scan => Ok(Key { vk, scan }),
        })
        .collect()
}

fn scan_code(vk: u16) -> u16 {
    // SAFETY: MapVirtualKeyW takes plain integers and has no other preconditions.
    unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 }
}

/// Sends one key event. False when SendInput didn't take it.
fn send_key(scan: u16, up: bool) -> bool {
    // No KEYEVENTF_EXTENDEDKEY, also not for extended keys such as Win: deliberate parity with sendkeys.ps1.
    let flags = if up {
        KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_SCANCODE
    };
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    // SAFETY: one fully initialised INPUT, and cbSize is the size of that struct.
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
}

/// Presses the keys in order, holds them, and releases them in reverse order. False when any SendInput call failed.
/// A key that was pressed is always released again, so a failure never leaves a modifier held down.
/// Failures are only reported once everything is released: no output goes between a key down and its key up.
fn send_combo(keys: &[Key]) -> bool {
    let mut failures = Vec::new();
    let mut pressed = 0;
    for key in keys {
        if !send_key(key.scan, false) {
            failures.push(("down", key.vk, io::Error::last_os_error()));
            break;
        }
        pressed += 1;
        sleep(KEY_GAP);
    }
    if failures.is_empty() {
        sleep(HOLD);
    }
    for key in keys[..pressed].iter().rev() {
        if !send_key(key.scan, true) {
            failures.push(("up", key.vk, io::Error::last_os_error()));
        }
        sleep(KEY_GAP);
    }
    for (direction, vk, error) in &failures {
        write_line(
            io::stderr(),
            &format!("edge-native: SendInput {direction} failed for {vk}: {error}"),
        );
    }
    failures.is_empty()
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
        Err(message) => return bad_arguments(&message),
    };
    // Every key is checked before the first one is pressed.
    let keys = match to_keys(&vks, scan_code) {
        Ok(keys) => keys,
        Err(message) => return bad_arguments(&message),
    };
    if send_combo(&keys) {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

// These tests cover argument handling and the output helper only. Nothing here may call SendInput or press a key.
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

    #[test]
    fn keys_get_their_scan_codes() {
        assert_eq!(
            to_keys(&[17, 80], |vk| vk + 100),
            Ok(vec![Key { vk: 17, scan: 117 }, Key { vk: 80, scan: 180 }])
        );
    }

    #[test]
    fn a_key_without_a_scan_code_rejects_the_whole_combo() {
        assert!(to_keys(&[17, 80], |vk| if vk == 80 { 0 } else { 29 }).is_err());
    }
}
