// edge-native sendkeys <vk> <vk> ...
// Presses a key combo via SendInput using hardware scan codes, like discord-edge/helper/sendkeys.ps1.

use std::io;
use std::thread::sleep;
use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC, VIRTUAL_KEY,
};

use crate::write_line;

const KEY_GAP: Duration = Duration::from_millis(15);
const HOLD: Duration = Duration::from_millis(60);

/// A key to press: its virtual-key code and the hardware scan code that is sent for it.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Key {
    vk: u16,
    scan: u16,
}

/// Parses the arguments after `sendkeys`. Pure: no Win32 calls, nothing is pressed.
pub fn parse_args<I: Iterator<Item = String>>(args: I) -> Result<Vec<u16>, String> {
    let vks = args
        .map(|a| parse_vk(&a))
        .collect::<Result<Vec<u16>, String>>()?;
    if vks.is_empty() {
        return Err("sendkeys needs at least one key".into());
    }
    Ok(vks)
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
pub fn to_keys(vks: &[u16], map: impl Fn(u16) -> u16) -> Result<Vec<Key>, String> {
    vks.iter()
        .map(|&vk| match map(vk) {
            0 => Err(format!(
                "virtual-key code {vk} has no scan code on this keyboard"
            )),
            scan => Ok(Key { vk, scan }),
        })
        .collect()
}

pub fn scan_code(vk: u16) -> u16 {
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
pub fn send_combo(keys: &[Key]) -> bool {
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

// Nothing here may call SendInput or press a key.
#[cfg(test)]
mod tests {
    use super::*;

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
