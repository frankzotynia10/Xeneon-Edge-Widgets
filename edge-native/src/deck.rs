// edge-native deck
// The Deck widget's key sender, like edge-dashboard/deck-keys.ps1. Started and kept running by deck.js.
// stdin, one command per line:
//   K <vk>,<vk>,...     press the keys in order, then release them in reverse (a hotkey combo)
//   T <base64 utf-8>    type the text as Unicode characters
//   V <0-100>           set the system volume (default playback device); above 0 also unmutes
//   M                   mute / unmute the system volume
//   AV <0-100> <proc>   set one app's volume (all its audio sessions); above 0 also unmutes
//   AM <proc>           mute / unmute one app
//   W <proc>,<proc>     the apps to report with "avol" lines
//   S                   turn all screens off (any mouse move, key or touch wakes them)
//   B                   read the mouse / keyboard batteries now (they're also read once a minute; see battery.rs)
// stdout:
//   vol <0-100|-> <0|1>               the system volume and whether it's muted, whenever it changes
//   avol <proc> <0-100|-> <0|1>       a watched app's volume ("-" = no audio session right now)
//   bats <id>|<0-100|->|<0|1>|<name>;...   wireless mouse / keyboard batteries, after each read
//   fg <process> <0|1> <window class>   whenever the foreground window (or whether it fills its screen) changes;
//                                       1 = it covers the whole monitor, like a fullscreen game
//   ok | err <message>            after each command
// Keys go to whatever window has focus. The dashboard never takes focus, so that's the game or app you're in.
// Any other line is ignored, with no reply: deck.js pairs each ok or err with a command, first in, first out.
//
// Four threads, as in the script, and none of them waits for another except where it says so:
//   commands    reads stdin and does what each line asks, one after the other. A key press waits for nothing but
//               the commands before it.
//   volume      looks at the system volume 4 times a second and at the watched apps twice a second
//   batteries   asks the mice and keyboards at the start, once a minute and on "B", at below-normal priority
//   foreground  the thread that calls run(): told by Windows when the foreground window changes, and looks again
//               every 2 seconds
// The commands and the volume thread take turns at the volume mixer (one lock), so a "vol" line is never older
// than the one before it. Each line to stdout is written whole, under one lock.
//
// Unlike the script: a key code outside 1-254 is refused and nothing is pressed; after a failed SendInput the keys
// that went down are still let go of; stdout is UTF-8; and what fails in the background (no playback device, a
// device that can't be asked) is written to stderr once.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    MAPVK_VK_TO_VSC, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetMessageW, GetShellWindow,
    GetWindowRect, GetWindowThreadProcessId, PostMessageW, SetTimer, MSG,
};

use crate::battery::Scanner;
use crate::failure::Failure;
use crate::log::Log;
use crate::process::process_name;
use crate::text::same_ignoring_case;
use crate::write_line;

// ---------- the numbers the script runs on ----------

/// After the keys went down they are held this long: some games miss a key that goes down and up in one frame.
/// The modifiers are let go of this long after the key.
const KEY_HOLD_MS: u32 = 30;
/// "S" waits for the finger to lift first, or that touch wakes the screens straight back up.
const SCREENS_OFF_AFTER_MS: u32 = 600;
// PostMessage(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER, 2 = off)
const HWND_BROADCAST: isize = 0xFFFF;
const WM_SYSCOMMAND: u32 = 0x0112;
const SC_MONITORPOWER: usize = 0xF170;
const MONITOR_OFF: isize = 2;
/// The volume thread sleeps this long between two looks: the system volume every time, the apps every other time.
const VOLUME_EVERY: Duration = Duration::from_millis(250);
const BATTERIES_EVERY: Duration = Duration::from_secs(60);
/// A make of device that can't be read fails again with every scan, so a minute and the scan itself apart. That is
/// one failure that stays, and not a new one each time, which it would be with the 30 seconds of the other failures:
/// a line in dashboard.log every minute. It is new again when no scan has failed for this long.
const BATTERIES_QUIET_AGAIN_AFTER: Duration = Duration::from_secs(5 * 60);
// The foreground window: Windows tells when it changes, and it is looked at again every 2 seconds, because a game
// can go fullscreen after it got the focus.
const EVENT_SYSTEM_FOREGROUND: u32 = 3;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const WM_TIMER: u32 = 0x0113;
const FOREGROUND_EVERY_MS: u32 = 2000;
/// A window's class name is asked for with room for this many characters.
const CLASS_NAME_ROOM: usize = 256;

const KEYEVENTF_EXTENDEDKEY: u32 = 1;
const KEYEVENTF_KEYUP: u32 = 2;
const KEYEVENTF_UNICODE: u32 = 4;
/// The keys that are sent as extended keys: PageUp, PageDown, End, Home, the arrows, Insert, Delete, both Win keys,
/// numpad Divide, NumLock, right Ctrl and right Alt.
const EXTENDED_KEYS: [u16; 16] = [
    0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2D, 0x2E, 0x5B, 0x5C, 0x6F, 0x90, 0xA3, 0xA5,
];

/// Parses the arguments after `deck`: there are none.
pub fn parse_args<I: Iterator<Item = String>>(mut args: I) -> Result<(), String> {
    match args.next() {
        None => Ok(()),
        Some(extra) => Err(format!("unexpected argument \"{extra}\" after deck")),
    }
}

// ---------- the lines from stdin ----------

#[derive(Debug, PartialEq, Clone)]
enum Command {
    /// The virtual-key codes of a combo, modifiers first. Never empty.
    Keys(Vec<u16>),
    /// The text to type, as UTF-16 code units.
    Text(Vec<u16>),
    /// Any whole number: it is brought into 0-100 where it is used.
    Volume(i32),
    Mute,
    AppVolume {
        percent: i32,
        process: String,
    },
    AppMute(String),
    Watch(Vec<String>),
    ScreensOff,
    Batteries,
}

/// A line from stdin. None when it is not a command: such a line gets no reply. Err is a command that can't be
/// done, which gets "err". Read the way the script reads it: the letter has to be the first thing on the line.
fn parse_command(line: &str) -> Option<Result<Command, String>> {
    if let Some(keys) = line.strip_prefix("K ") {
        Some(parse_keys(keys).map(Command::Keys))
    } else if let Some(text) = line.strip_prefix("T ") {
        Some(decode_text(text).map(Command::Text))
    } else if let Some(percent) = line.strip_prefix("V ") {
        Some(parse_int(percent).map(Command::Volume))
    } else if line == "M" {
        Some(Ok(Command::Mute))
    } else if line == "S" {
        Some(Ok(Command::ScreensOff))
    } else if let Some(rest) = line.strip_prefix("AV ") {
        // AV <percent> <process>: the process is everything after the second space.
        let (percent, process) = match rest.split_once(' ') {
            Some((percent, process)) => (percent, Some(process)),
            None => (rest, None),
        };
        Some(match process {
            None => Err("AV needs a volume and a process".into()),
            Some(process) => parse_int(percent).map(|percent| Command::AppVolume {
                percent,
                process: process.to_string(),
            }),
        })
    } else if let Some(process) = line.strip_prefix("AM ") {
        Some(Ok(Command::AppMute(process.to_string())))
    } else if let Some(apps) = line.strip_prefix("W ") {
        let apps = apps.split(',').filter(|app| !app.is_empty());
        Some(Ok(Command::Watch(apps.map(str::to_string).collect())))
    } else if line == "B" {
        Some(Ok(Command::Batteries))
    } else {
        None
    }
}

/// A whole number the way .NET's int.Parse reads it: spaces around it, a sign in front of it, and nothing else.
fn parse_int(text: &str) -> Result<i32, String> {
    let not_a_number = || format!("\"{text}\" is not a whole number");
    let space = |c: char| c == ' ' || ('\u{9}'..='\u{d}').contains(&c);
    let rest = text.trim_start_matches(space);
    let (negative, rest) = match rest.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, rest.strip_prefix('+').unwrap_or(rest)),
    };
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let (digits, after) = rest.split_at(end);
    // .NET also lets NULs follow.
    let after = after.trim_start_matches(space).trim_start_matches('\0');
    if digits.is_empty() || !after.is_empty() {
        return Err(not_a_number());
    }
    let mut value: i64 = 0;
    for digit in digits.bytes() {
        value = value * 10 + i64::from(digit - b'0');
        if value > i64::from(u32::MAX) {
            break;
        }
    }
    i32::try_from(if negative { -value } else { value })
        .map_err(|_| format!("{} is too large or too small a number", text.trim()))
}

/// The keys of "K": numbers separated by commas. The script presses whatever number it is given; here one that is
/// not a key (outside 1-254) is refused, and then none of the keys is pressed.
fn parse_keys(keys: &str) -> Result<Vec<u16>, String> {
    keys.split(',')
        .map(|key| match parse_int(key)? {
            vk @ 1..=254 => Ok(vk as u16),
            vk => Err(format!("key code {vk} is out of range (1-254)")),
        })
        .collect()
}

/// The text of "T": base64 of UTF-8, as UTF-16 code units.
fn decode_text(base64: &str) -> Result<Vec<u16>, String> {
    Ok(decode_utf8(&decode_base64(base64)?))
}

/// UTF-8 as UTF-16 code units, the way the script's .NET reads it (Encoding.UTF8.GetString). Bytes that are not
/// UTF-8 become U+FFFD, one for each piece .NET takes them apart in: a byte that can't start a character; the start
/// of a character up to where it goes wrong; and, unlike most decoders, a first and second byte that can't go
/// together (too long a form, half a surrogate pair, past U+10FFFF) as one piece.
fn decode_utf8(bytes: &[u8]) -> Vec<u16> {
    const REPLACEMENT: u16 = 0xFFFD;
    let mut units = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let first = bytes[at];
        // How many bytes follow the first, and the bits the first one gives.
        let (more, bits) = match first {
            0x00..=0x7F => (0, first),
            0xC2..=0xDF => (1, first & 0x1F),
            0xE0..=0xEF => (2, first & 0x0F),
            0xF0..=0xF4 => (3, first & 0x07),
            _ => {
                units.push(REPLACEMENT);
                at += 1;
                continue;
            }
        };
        let mut code = u32::from(bits);
        let mut taken = 1;
        let mut whole = true;
        while taken <= more {
            let Some(&next) = bytes.get(at + taken).filter(|&&next| next & 0xC0 == 0x80) else {
                // Cut short. The byte that is there instead is looked at again, as a first byte.
                whole = false;
                break;
            };
            code = (code << 6) | u32::from(next & 0x3F);
            taken += 1;
            let fits = match first {
                0xE0 => next >= 0xA0,
                0xED => next < 0xA0,
                0xF0 => next >= 0x90,
                0xF4 => next < 0x90,
                _ => true,
            };
            if taken == 2 && !fits {
                whole = false;
                break;
            }
        }
        at += taken;
        match char::from_u32(code).filter(|_| whole) {
            Some(c) => units.extend(c.encode_utf16(&mut [0; 2]).iter()),
            None => units.push(REPLACEMENT),
        }
    }
    units
}

/// Base64 the way .NET's Convert.FromBase64String reads it: spaces, tabs and line ends anywhere, one or two "=" at
/// the very end where the last group is short, and nothing else. It also takes "==" after three characters, and
/// then gives one byte, as .NET does.
fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    let bad_character = || Err::<Vec<u8>, String>("the text is not base64".to_string());
    let bad_length = || Err::<Vec<u8>, String>("the base64 text is cut short".to_string());
    let space = |c: u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n');
    let mut text = text.as_bytes();
    while let [rest @ .., last] = text {
        if !space(*last) {
            break;
        }
        text = rest;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    // The characters of one group of four, 6 bits each, and how many there are.
    let (mut group, mut count) = (0u32, 0);
    let mut at = 0;
    while at < text.len() {
        let c = text[at];
        at += 1;
        let code = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            c if space(c) => continue,
            b'=' => {
                // The end: "=" after three characters, or "==" after two (or three).
                if at == text.len() {
                    if count != 3 {
                        return bad_length();
                    }
                    out.extend([(group >> 10) as u8, (group >> 2) as u8]);
                    return Ok(out);
                }
                while at < text.len() - 1 && space(text[at]) {
                    at += 1;
                }
                if at == text.len() - 1 && text[at] == b'=' {
                    if count != 2 && count != 3 {
                        return bad_length();
                    }
                    out.push((group >> 4) as u8);
                    return Ok(out);
                }
                return bad_character();
            }
            _ => return bad_character(),
        };
        group = (group << 6) | u32::from(code);
        count += 1;
        if count == 4 {
            out.extend([(group >> 16) as u8, (group >> 8) as u8, group as u8]);
            (group, count) = (0, 0);
        }
    }
    if count != 0 {
        return bad_length();
    }
    Ok(out)
}

// ---------- keys ----------

/// One key event as SendInput takes it.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct KeyEvent {
    pub vk: u16,
    pub scan: u16,
    pub flags: u32,
}

/// One step of pressing keys.
#[derive(Debug, PartialEq, Clone)]
enum Step {
    /// These events in one SendInput call.
    Send(Vec<KeyEvent>),
    /// Nothing for this many milliseconds.
    Wait(u32),
}

/// A key going down or up, by its virtual-key code, with its scan code alongside.
fn key_event(vk: u16, up: bool, scan: u16) -> KeyEvent {
    let extended = if EXTENDED_KEYS.contains(&vk) {
        KEYEVENTF_EXTENDEDKEY
    } else {
        0
    };
    KeyEvent {
        vk,
        scan,
        flags: if up { KEYEVENTF_KEYUP } else { 0 } | extended,
    }
}

/// A combo: all keys down at once, then the last key up alone, then the modifiers up in reverse order.
/// Games read the modifiers when they handle the key-up, so in one batch the release looks like a plain key, and
/// bindings that fire on release never ran.
fn combo_steps(vks: &[u16], mut scan_code: impl FnMut(u16) -> u16) -> Vec<Step> {
    let Some((&key, modifiers)) = vks.split_last() else {
        return Vec::new();
    };
    let mut event = |vk: u16, up: bool| key_event(vk, up, scan_code(vk));
    let mut steps = vec![
        Step::Send(vks.iter().map(|&vk| event(vk, false)).collect()),
        Step::Wait(KEY_HOLD_MS),
        Step::Send(vec![event(key, true)]),
    ];
    if !modifiers.is_empty() {
        steps.push(Step::Wait(KEY_HOLD_MS));
        steps.push(Step::Send(
            modifiers.iter().rev().map(|&vk| event(vk, true)).collect(),
        ));
    }
    steps
}

/// Text: each UTF-16 code unit goes down and up as a Unicode character, one SendInput call for each.
fn text_steps(units: &[u16]) -> Vec<Step> {
    let event = |unit: u16, up: bool| KeyEvent {
        vk: 0,
        scan: unit,
        flags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 },
    };
    units
        .iter()
        .map(|&unit| Step::Send(vec![event(unit, false), event(unit, true)]))
        .collect()
}

/// A SendInput call that did not take every event.
#[derive(Debug, PartialEq, Clone)]
pub struct SendFailure {
    /// How many of the events Windows did take.
    pub sent: u32,
    pub why: String,
}

/// What pressing keys needs from the PC, and the two other things a command can ask of it.
pub trait Keyboard {
    /// The scan code of a key (MapVirtualKey).
    fn scan_code(&mut self, vk: u16) -> u16;
    /// SendInput.
    fn send(&mut self, events: &[KeyEvent]) -> Result<(), SendFailure>;
    fn wait(&mut self, ms: u32);
    /// PostMessage.
    fn post(&mut self, window: isize, message: u32, wparam: usize, lparam: isize);
    /// Has the batteries read now, by the thread that reads them. Does not wait for it.
    fn scan_batteries(&mut self);
}

/// Presses a combo. When Windows refuses a step, the steps after it are still done: they only let go of keys, and
/// a key that stays down is worse than a key-up too many. Unless nothing went down at all.
fn press<K: Keyboard>(keyboard: &mut K, steps: &[Step]) -> Result<(), String> {
    let mut failed = None;
    for (at, step) in steps.iter().enumerate() {
        match step {
            Step::Wait(ms) => keyboard.wait(*ms),
            Step::Send(events) => {
                if let Err(failure) = keyboard.send(events) {
                    let nothing_is_down = at == 0 && failure.sent == 0;
                    failed.get_or_insert(failure.why);
                    if nothing_is_down {
                        break;
                    }
                }
            }
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Types text. It stops at the first character Windows refuses, as the script does.
fn type_text<K: Keyboard>(keyboard: &mut K, steps: &[Step]) -> Result<(), String> {
    for step in steps {
        match step {
            Step::Wait(ms) => keyboard.wait(*ms),
            Step::Send(events) => keyboard.send(events).map_err(|failure| failure.why)?,
        }
    }
    Ok(())
}

// ---------- volume ----------

/// The volume mixer of the default playback device. The real one is WindowsMixer; the tests have their own.
pub trait Mixer {
    /// One program's entry in the mixer.
    type Session;
    /// A volume that can be read and set: the device's, or a session's.
    type Volume;
    /// The default playback device's volume. Asked for afresh each time, so switching speakers just works.
    fn endpoint(&mut self) -> Result<Self::Volume, Failure>;
    /// Every session on the default playback device, with the id of its process (0 = Windows' own sounds).
    fn sessions(&mut self) -> Result<Vec<(u32, Self::Session)>, Failure>;
    /// The name of a running process, or None when it is gone.
    fn process_name(&mut self, pid: u32) -> Option<String>;
    fn session_volume(&mut self, session: &Self::Session) -> Result<Self::Volume, Failure>;
    fn level(&mut self, volume: &Self::Volume) -> Result<f32, Failure>;
    fn muted(&mut self, volume: &Self::Volume) -> Result<bool, Failure>;
    fn set_level(&mut self, volume: &Self::Volume, level: f32) -> Result<(), Failure>;
    fn set_muted(&mut self, volume: &Self::Volume, muted: bool) -> Result<(), Failure>;
}

/// A volume from 0 to 100 as the mixer takes it.
fn level_of(percent: i32) -> f32 {
    percent.clamp(0, 100) as f32 / 100.0
}

/// A mixer's volume as a whole percentage, the way the script rounds it: the level times 100 as a float, and then
/// .NET's Math.Round on that, which sends a half to the even neighbour.
fn percent_of(level: f32) -> i32 {
    let rounded = f64::from(level * 100.0).round_ties_even();
    // What .NET's cast gives for a number that no int can hold. No mixer has such a level.
    if rounded.is_nan() || rounded >= 2_147_483_648.0 || rounded < -2_147_483_648.0 {
        return i32::MIN;
    }
    rounded as i32
}

/// "<0-100> <muted 0|1>", or "- 0" for a volume that is not there.
fn volume_text(volume: Option<(f32, bool)>) -> String {
    match volume {
        Some((level, muted)) => format!("{} {}", percent_of(level), u8::from(muted)),
        None => "- 0".into(),
    }
}

/// The volume controls of every session that belongs to a process with this name (Discord has several).
fn app_sessions<M: Mixer>(mixer: &mut M, process: &str) -> Result<Vec<M::Volume>, Failure> {
    let mut volumes = Vec::new();
    for (pid, session) in mixer.sessions()? {
        if pid == 0 {
            continue;
        }
        let Some(name) = mixer.process_name(pid) else {
            continue;
        };
        if same_ignoring_case(&name, process) {
            volumes.push(mixer.session_volume(&session)?);
        }
    }
    Ok(volumes)
}

fn set_volume<M: Mixer>(mixer: &mut M, percent: i32) -> Result<(), Failure> {
    let endpoint = mixer.endpoint()?;
    mixer.set_level(&endpoint, level_of(percent))?;
    if percent > 0 {
        // Dragging up unmutes, like the Windows slider.
        mixer.set_muted(&endpoint, false)?;
    }
    Ok(())
}

fn toggle_mute<M: Mixer>(mixer: &mut M) -> Result<(), Failure> {
    let endpoint = mixer.endpoint()?;
    let muted = mixer.muted(&endpoint)?;
    mixer.set_muted(&endpoint, !muted)
}

fn set_app_volume<M: Mixer>(mixer: &mut M, process: &str, percent: i32) -> Result<(), Failure> {
    for volume in app_sessions(mixer, process)? {
        mixer.set_level(&volume, level_of(percent))?;
        if percent > 0 {
            mixer.set_muted(&volume, false)?;
        }
    }
    Ok(())
}

/// Mutes or unmutes every session of an app, going by its first one. False when it has none.
fn toggle_app_mute<M: Mixer>(mixer: &mut M, process: &str) -> Result<bool, Failure> {
    let volumes = app_sessions(mixer, process)?;
    let Some(first) = volumes.first() else {
        return Ok(false);
    };
    let muted = mixer.muted(first)?;
    for volume in &volumes {
        mixer.set_muted(volume, !muted)?;
    }
    Ok(true)
}

fn read_system<M: Mixer>(mixer: &mut M) -> Result<(f32, bool), Failure> {
    let endpoint = mixer.endpoint()?;
    Ok((mixer.level(&endpoint)?, mixer.muted(&endpoint)?))
}

/// An app's volume: that of its first session. None when it has no session right now.
fn read_app<M: Mixer>(mixer: &mut M, process: &str) -> Result<Option<(f32, bool)>, Failure> {
    let volumes = app_sessions(mixer, process)?;
    let Some(first) = volumes.first() else {
        return Ok(None);
    };
    Ok(Some((mixer.level(first)?, mixer.muted(first)?)))
}

/// What was last said about the volume, so that it is only said again when it changes; and the apps to tell about.
#[derive(Debug, Default)]
struct Volumes {
    system: Option<String>,
    watched: Vec<String>,
    /// App -> what was last said about it. An app is the same app whatever its case.
    apps: Vec<(String, String)>,
}

impl Volumes {
    /// "vol <0-100> <0|1 muted>" when it changed, from here or anywhere else. "vol - 0" without a playback device.
    fn report_system<M: Mixer>(
        &mut self,
        mixer: &mut M,
        say: &mut dyn FnMut(&str),
        failed: &mut dyn FnMut(String),
    ) {
        let volume = read_system(mixer).map_err(|Failure(why)| {
            failed(format!("the system volume can't be read: {why}"));
        });
        let line = format!("vol {}", volume_text(volume.ok()));
        if self.system.as_deref() != Some(&line) {
            say(&line);
            self.system = Some(line);
        }
    }

    /// "avol <process> <0-100|-> <0|1>" for each watched app whose volume changed; "-" = it has no audio right now.
    fn report_apps<M: Mixer>(
        &mut self,
        mixer: &mut M,
        say: &mut dyn FnMut(&str),
        failed: &mut dyn FnMut(String),
    ) {
        for app in &self.watched {
            let volume = read_app(mixer, app).unwrap_or_else(|Failure(why)| {
                failed(format!("the apps' volumes can't be read: {why}"));
                None
            });
            let value = volume_text(volume);
            match self
                .apps
                .iter_mut()
                .find(|(known, _)| same_ignoring_case(known, app))
            {
                Some((_, last)) if *last == value => continue,
                Some((_, last)) => last.clone_from(&value),
                None => self.apps.push((app.clone(), value.clone())),
            }
            say(&format!("avol {app} {value}"));
        }
    }

    /// "W": these apps from now on, and each of them is told about at the next look.
    fn watch(&mut self, apps: Vec<String>) {
        self.watched = apps;
        self.apps.clear();
    }
}

// ---------- the foreground window ----------

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// The windows on the screen. The real one is WindowsDesktop; the tests have their own. A window is the number
/// Windows knows it by; 0 is no window.
pub trait Desktop {
    fn foreground(&mut self) -> isize;
    fn shell_window(&mut self) -> isize;
    fn desktop_window(&mut self) -> isize;
    fn window_rect(&mut self, window: isize) -> Option<Rect>;
    /// The whole area of the monitor the window is on (the nearest one when it is on none).
    fn monitor_rect(&mut self, window: isize) -> Option<Rect>;
    /// The id of the window's process, 0 when it can't be told.
    fn process_id(&mut self, window: isize) -> u32;
    fn process_name(&mut self, pid: u32) -> Option<String>;
    /// Empty when it can't be told.
    fn class_name(&mut self, window: isize) -> String;
}

/// True when a window covers its whole monitor (borderless or exclusive fullscreen), and is not more than 2 pixels
/// wider or higher than it: that is a maximized window, whose frame hangs over the edges.
fn covers(window: Rect, monitor: Rect) -> bool {
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
        && window.right.wrapping_sub(window.left)
            <= monitor.right.wrapping_sub(monitor.left).wrapping_add(2)
        && window.bottom.wrapping_sub(window.top)
            <= monitor.bottom.wrapping_sub(monitor.top).wrapping_add(2)
}

fn fills_screen<D: Desktop>(desktop: &mut D, window: isize) -> bool {
    if window == desktop.shell_window() || window == desktop.desktop_window() {
        return false;
    }
    let Some(rect) = desktop.window_rect(window) else {
        return false;
    };
    let Some(monitor) = desktop.monitor_rect(window) else {
        return false;
    };
    covers(rect, monitor)
}

/// "fg <process> <0|1> <window class>", or None while no window is in front. The process goes without ".exe", and
/// is "?" when it can't be read.
fn foreground_line<D: Desktop>(desktop: &mut D) -> Option<String> {
    let window = desktop.foreground();
    if window == 0 {
        return None;
    }
    let name = match desktop.process_id(window) {
        // What .NET calls process 0, which is what a window that is just going away says it belongs to.
        0 => "Idle".to_string(),
        pid => desktop.process_name(pid).unwrap_or_else(|| "?".into()),
    };
    let class = desktop.class_name(window);
    let fills = u8::from(fills_screen(desktop, window));
    // A line break in a class name would end the line.
    Some(format!("fg {name} {fills} {class}").replace(['\r', '\n'], " "))
}

/// The last "fg" line, so that it is only said again when it changes.
#[derive(Debug, Default)]
struct Foreground {
    last: Option<String>,
}

impl Foreground {
    fn report<D: Desktop>(&mut self, desktop: &mut D, say: &mut dyn FnMut(&str)) {
        let Some(line) = foreground_line(desktop) else {
            return;
        };
        if self.last.as_deref() != Some(&line) {
            say(&line);
            self.last = Some(line);
        }
    }
}

// ---------- doing what a line asks ----------

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Where a command's lines go (`say`: stdout) and where what failed on the way goes (`failed`: stderr).
struct Voice<'a> {
    say: &'a mut dyn FnMut(&str),
    failed: &'a mut dyn FnMut(String),
}

/// Does one command. Err is why it could not be done. A change to the volume is reported before this returns, so
/// the "vol" or "avol" line comes before the "ok".
fn execute<K: Keyboard, M: Mixer>(
    command: Command,
    keyboard: &mut K,
    mixer: &mut M,
    volumes: &Mutex<Volumes>,
    voice: &mut Voice,
) -> Result<(), String> {
    let failure = |Failure(why)| why;
    match command {
        Command::Keys(vks) => {
            let steps = combo_steps(&vks, |vk| keyboard.scan_code(vk));
            press(keyboard, &steps)
        }
        Command::Text(units) => type_text(keyboard, &text_steps(&units)),
        Command::Volume(percent) => {
            let mut volumes = lock(volumes);
            set_volume(mixer, percent).map_err(failure)?;
            volumes.report_system(mixer, voice.say, voice.failed);
            Ok(())
        }
        Command::Mute => {
            let mut volumes = lock(volumes);
            toggle_mute(mixer).map_err(failure)?;
            volumes.report_system(mixer, voice.say, voice.failed);
            Ok(())
        }
        Command::AppVolume { percent, process } => {
            let mut volumes = lock(volumes);
            set_app_volume(mixer, &process, percent).map_err(failure)?;
            volumes.report_apps(mixer, voice.say, voice.failed);
            Ok(())
        }
        Command::AppMute(process) => {
            let mut volumes = lock(volumes);
            // An app without a session has nothing to mute, and nothing is reported, as in the script.
            if toggle_app_mute(mixer, &process).map_err(failure)? {
                volumes.report_apps(mixer, voice.say, voice.failed);
            }
            Ok(())
        }
        Command::Watch(apps) => {
            let mut volumes = lock(volumes);
            volumes.watch(apps);
            volumes.report_apps(mixer, voice.say, voice.failed);
            Ok(())
        }
        Command::ScreensOff => {
            keyboard.wait(SCREENS_OFF_AFTER_MS);
            keyboard.post(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER, MONITOR_OFF);
            Ok(())
        }
        Command::Batteries => {
            keyboard.scan_batteries();
            Ok(())
        }
    }
}

/// One line from stdin: does it, and replies "ok" or "err <why>". A line that is not a command gets no reply.
fn handle_line<K: Keyboard, M: Mixer>(
    line: &str,
    keyboard: &mut K,
    mixer: &mut M,
    volumes: &Mutex<Volumes>,
    voice: &mut Voice,
) {
    let Some(command) = parse_command(line) else {
        return;
    };
    match command.and_then(|command| execute(command, keyboard, mixer, volumes, voice)) {
        Ok(()) => (voice.say)("ok"),
        Err(why) => (voice.say)(&format!("err {}", why.replace(['\r', '\n'], " "))),
    }
}

/// The lines in what was read from stdin up to a line feed. The script's reader also ends a line at a carriage
/// return, so a line is cut there too. The sleep cover's (sleep.rs) does the same.
pub fn lines_of(read: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(read);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    text.split('\r').map(str::to_string).collect()
}

// ---------- Windows ----------

/// The keyboard, the screens and the battery thread, for the commands.
struct WindowsKeyboard {
    batteries: Sender<()>,
}

impl Keyboard for WindowsKeyboard {
    fn scan_code(&mut self, vk: u16) -> u16 {
        // SAFETY: MapVirtualKeyW takes plain integers and has no other preconditions.
        unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 }
    }

    fn send(&mut self, events: &[KeyEvent]) -> Result<(), SendFailure> {
        let inputs: Vec<INPUT> = events
            .iter()
            .map(|event| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(event.vk),
                        wScan: event.scan,
                        dwFlags: KEYBD_EVENT_FLAGS(event.flags),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            })
            .collect();
        // SAFETY: fully initialised INPUTs, and cbSize is the size of that struct.
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            return Ok(());
        }
        Err(SendFailure {
            sent,
            why: format!("SendInput failed: {}", io::Error::last_os_error()),
        })
    }

    fn wait(&mut self, ms: u32) {
        thread::sleep(Duration::from_millis(u64::from(ms)));
    }

    fn post(&mut self, window: isize, message: u32, wparam: usize, lparam: isize) {
        // SAFETY: a plain call. Whether it worked is not looked at, as in the script.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(window as *mut _)),
                message,
                WPARAM(wparam),
                LPARAM(lparam),
            )
        };
    }

    fn scan_batteries(&mut self) {
        let _ = self.batteries.send(());
    }
}

/// The volume mixer. Each thread that uses one has its own, and has COM set up.
struct WindowsMixer {
    enumerator: Option<IMMDeviceEnumerator>,
    /// Passed along with every volume change, so that whoever listens can tell it is ours.
    context: GUID,
}

enum WindowsVolume {
    Endpoint(IAudioEndpointVolume),
    Session(ISimpleAudioVolume),
}

impl WindowsMixer {
    fn new(context: GUID) -> Self {
        Self {
            enumerator: None,
            context,
        }
    }

    /// The default playback device, asked for anew.
    fn device(&mut self) -> Result<IMMDevice, Failure> {
        // SAFETY: plain COM calls; COM is set up on this thread.
        unsafe {
            let enumerator = match &self.enumerator {
                Some(enumerator) => enumerator,
                None => {
                    self.enumerator
                        .insert(CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?)
                }
            };
            Ok(enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?)
        }
    }
}

impl Mixer for WindowsMixer {
    type Session = IAudioSessionControl2;
    type Volume = WindowsVolume;

    fn endpoint(&mut self) -> Result<WindowsVolume, Failure> {
        let device = self.device()?;
        // SAFETY: a plain COM call on a live device.
        Ok(WindowsVolume::Endpoint(unsafe {
            device.Activate(CLSCTX_ALL, None)?
        }))
    }

    fn sessions(&mut self) -> Result<Vec<(u32, IAudioSessionControl2)>, Failure> {
        let device = self.device()?;
        // SAFETY: plain COM calls on live objects.
        unsafe {
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let list = manager.GetSessionEnumerator()?;
            let mut sessions = Vec::new();
            for index in 0..list.GetCount()? {
                let session: IAudioSessionControl2 = list.GetSession(index)?.cast()?;
                sessions.push((session.GetProcessId()?, session));
            }
            Ok(sessions)
        }
    }

    fn process_name(&mut self, pid: u32) -> Option<String> {
        process_name(pid)
    }

    fn session_volume(
        &mut self,
        session: &IAudioSessionControl2,
    ) -> Result<WindowsVolume, Failure> {
        Ok(WindowsVolume::Session(session.cast()?))
    }

    fn level(&mut self, volume: &WindowsVolume) -> Result<f32, Failure> {
        // SAFETY: a plain COM call on a live object.
        Ok(unsafe {
            match volume {
                WindowsVolume::Endpoint(endpoint) => endpoint.GetMasterVolumeLevelScalar()?,
                WindowsVolume::Session(session) => session.GetMasterVolume()?,
            }
        })
    }

    fn muted(&mut self, volume: &WindowsVolume) -> Result<bool, Failure> {
        // SAFETY: a plain COM call on a live object.
        Ok(unsafe {
            match volume {
                WindowsVolume::Endpoint(endpoint) => endpoint.GetMute()?,
                WindowsVolume::Session(session) => session.GetMute()?,
            }
        }
        .as_bool())
    }

    fn set_level(&mut self, volume: &WindowsVolume, level: f32) -> Result<(), Failure> {
        // SAFETY: a plain COM call on a live object; the context outlives it.
        unsafe {
            match volume {
                WindowsVolume::Endpoint(endpoint) => {
                    endpoint.SetMasterVolumeLevelScalar(level, &self.context)?
                }
                WindowsVolume::Session(session) => session.SetMasterVolume(level, &self.context)?,
            }
        }
        Ok(())
    }

    fn set_muted(&mut self, volume: &WindowsVolume, muted: bool) -> Result<(), Failure> {
        // SAFETY: a plain COM call on a live object; the context outlives it.
        unsafe {
            match volume {
                WindowsVolume::Endpoint(endpoint) => endpoint.SetMute(muted, &self.context)?,
                WindowsVolume::Session(session) => session.SetMute(muted, &self.context)?,
            }
        }
        Ok(())
    }
}

struct WindowsDesktop;

fn hwnd(window: isize) -> HWND {
    HWND(window as *mut _)
}

impl Desktop for WindowsDesktop {
    fn foreground(&mut self) -> isize {
        // SAFETY: a plain call.
        unsafe { GetForegroundWindow() }.0 as isize
    }

    fn shell_window(&mut self) -> isize {
        // SAFETY: a plain call.
        unsafe { GetShellWindow() }.0 as isize
    }

    fn desktop_window(&mut self) -> isize {
        // SAFETY: a plain call.
        unsafe { GetDesktopWindow() }.0 as isize
    }

    fn window_rect(&mut self, window: isize) -> Option<Rect> {
        let mut rect = RECT::default();
        // SAFETY: the RECT is ours to be written to.
        unsafe { GetWindowRect(hwnd(window), &mut rect) }.ok()?;
        Some(rect_of(rect))
    }

    fn monitor_rect(&mut self, window: isize) -> Option<Rect> {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: plain calls; the MONITORINFO says how large it is.
        let found = unsafe {
            GetMonitorInfoW(
                MonitorFromWindow(hwnd(window), MONITOR_DEFAULTTONEAREST),
                &mut info,
            )
        };
        found.as_bool().then(|| rect_of(info.rcMonitor))
    }

    fn process_id(&mut self, window: isize) -> u32 {
        let mut pid = 0u32;
        // SAFETY: the number is ours to be written to.
        unsafe { GetWindowThreadProcessId(hwnd(window), Some(&mut pid)) };
        pid
    }

    fn process_name(&mut self, pid: u32) -> Option<String> {
        process_name(pid)
    }

    fn class_name(&mut self, window: isize) -> String {
        let mut name = [0u16; CLASS_NAME_ROOM];
        // SAFETY: the buffer is as long as the call is told.
        let len = unsafe { GetClassNameW(hwnd(window), &mut name) };
        String::from_utf16_lossy(&name[..(len.max(0) as usize).min(name.len())])
    }
}

fn rect_of(rect: RECT) -> Rect {
    Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

// ---------- the threads ----------

/// What the threads share.
struct Shared {
    /// stderr: each thing that fails is written once. The battery thread has a log of its own (battery_log).
    log: Mutex<Log<io::Stderr>>,
    volumes: Mutex<Volumes>,
    foreground: Mutex<Foreground>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn shared() -> &'static Shared {
    SHARED.get_or_init(|| Shared {
        log: Mutex::new(Log::new(io::stderr())),
        volumes: Mutex::new(Volumes::default()),
        foreground: Mutex::new(Foreground::default()),
    })
}

/// Writes one line to stdout, whole: stdout's own lock is held from its first byte to its last. When stdout is
/// gone so is deck.js, and the process ends.
fn say(line: &str) {
    let mut out = io::stdout().lock();
    let written = out
        .write_all(format!("{line}\n").as_bytes())
        .and_then(|()| out.flush());
    if written.is_err() {
        std::process::exit(0);
    }
}

/// Something failed in the background. Each distinct thing is written to stderr once.
fn tell<W: Write>(log: &mut Log<W>, now: Instant, line: &str) {
    log.failure(now, line, &format!("edge-native deck: {line}"));
}

/// Something failed on the commands, volume or foreground thread.
fn failed(line: String) {
    tell(&mut lock(&shared().log), Instant::now(), &line);
}

/// The log of the battery thread, which has one of its own: what fails there fails once a minute.
fn battery_log<W: Write>(to: W) -> Log<W> {
    Log::quiet_again_after(to, BATTERIES_QUIET_AGAIN_AFTER)
}

/// Sets COM up for a thread that uses the volume mixer. Without it every look at the mixer fails, and says so.
fn set_up_com() {
    if let Err(error) = windows::core::init_mta() {
        let Failure(why) = error.into();
        failed(format!("COM could not be set up: {why}"));
    }
}

/// Reads stdin and does each command in turn. When stdin closes, deck.js went away, and the process ends.
fn commands(batteries: Sender<()>, context: GUID) {
    set_up_com();
    let mut keyboard = WindowsKeyboard { batteries };
    let mut mixer = WindowsMixer::new(context);
    let mut stdin = io::stdin().lock();
    let mut read = Vec::new();
    loop {
        read.clear();
        match stdin.read_until(b'\n', &mut read) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                for line in lines_of(&read) {
                    let mut voice = Voice {
                        say: &mut |line| say(line),
                        failed: &mut failed,
                    };
                    handle_line(
                        &line,
                        &mut keyboard,
                        &mut mixer,
                        &shared().volumes,
                        &mut voice,
                    );
                }
            }
        }
    }
    std::process::exit(0);
}

/// Volume changed elsewhere (keyboard, Windows, an app): checked 4 times a second, sent only when it changes.
fn watch_volume(context: GUID) {
    set_up_com();
    let mut mixer = WindowsMixer::new(context);
    let mut look = 0u64;
    loop {
        {
            let mut volumes = lock(&shared().volumes);
            volumes.report_system(&mut mixer, &mut |line| say(line), &mut failed);
            if apps_are_due(look) {
                volumes.report_apps(&mut mixer, &mut |line| say(line), &mut failed);
            }
        }
        look += 1;
        thread::sleep(VOLUME_EVERY);
    }
}

/// The watched apps are looked at every other time the system volume is.
fn apps_are_due(look: u64) -> bool {
    look.is_multiple_of(2)
}

/// Reads the batteries at the start, once a minute, and whenever "B" asks. Off the command path, and at
/// below-normal priority: a slow device can't hold up a hotkey.
fn watch_batteries(requests: Receiver<()>) {
    // SAFETY: a plain call on this thread's own handle.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    let mut scanner = Scanner::new();
    let mut hid = crate::hid::Windows::new();
    let mut log = battery_log(io::stderr());
    let mut failed = |line: String| tell(&mut log, Instant::now(), &line);
    let mut scan = || say(&scanner.scan(&mut hid, &mut failed));
    let mut due = Instant::now();
    loop {
        let now = Instant::now();
        if now >= due {
            scan();
            due = Instant::now() + BATTERIES_EVERY;
            continue;
        }
        match requests.recv_timeout(due - now) {
            Ok(()) => scan(),
            Err(RecvTimeoutError::Timeout) => {}
            // The commands thread is gone, and the process with it in a moment.
            Err(RecvTimeoutError::Disconnected) => thread::sleep(due - now),
        }
    }
}

fn report_foreground() {
    lock(&shared().foreground).report(&mut WindowsDesktop, &mut |line| say(line));
}

/// Windows calls this, on the thread that set the hook, when another window comes to the front.
unsafe extern "system" fn foreground_changed(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    report_foreground();
}

/// Tells about the foreground window until the process ends. Returns only when Windows' message loop fails.
fn watch_foreground() {
    // SAFETY: plain calls. The hook calls back on this thread, from inside GetMessageW, and stays for as long as
    // the process does.
    unsafe {
        // Real pixels, for the fullscreen check. Older Windows does not have it, and goes without.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if hook.0.is_null() {
            failed(format!(
                "Windows will not tell when the foreground window changes ({}). It is looked at every {} seconds",
                io::Error::last_os_error(),
                FOREGROUND_EVERY_MS / 1000
            ));
        }
        report_foreground();
        SetTimer(None, 0, FOREGROUND_EVERY_MS, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.message == WM_TIMER {
                report_foreground();
            }
        }
    }
}

/// Runs the key sender until stdin closes or stdout is gone.
pub fn run() -> ExitCode {
    let could_not_start = |why: &str| {
        write_line(
            io::stderr(),
            &format!("edge-native: deck could not start: {why}"),
        );
        ExitCode::from(1)
    };
    let context = GUID::new().unwrap_or_default();
    let (batteries, requests) = mpsc::channel();
    type Work = Box<dyn FnOnce() + Send>;
    let threads: [(&str, Work); 3] = [
        ("commands", Box::new(move || commands(batteries, context))),
        ("volume", Box::new(move || watch_volume(context))),
        ("batteries", Box::new(move || watch_batteries(requests))),
    ];
    for (name, work) in threads {
        if let Err(error) = thread::Builder::new().name(name.into()).spawn(work) {
            return could_not_start(&error.to_string());
        }
    }
    watch_foreground();
    write_line(
        io::stderr(),
        "edge-native: deck stopped: Windows' message loop ended",
    );
    ExitCode::from(1)
}

// ---------- tests ----------
// No test presses a key, changes a volume, posts a message or looks at a window: the keyboard, the mixer and the
// desktop are made up. testdata/deck-golden.txt is what the script itself did and said on the same made-up PC, line
// for line: tools/deck-golden.ps1 runs the script's own code to write it.

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    const GOLDEN: &str = include_str!("../testdata/deck-golden.txt");

    struct Window {
        pid: u32,
        rect: Option<Rect>,
        monitor: Option<Rect>,
        class: String,
    }

    /// The made-up PC: tools/deck-golden.ps1, class Fake.
    #[derive(Default)]
    struct World {
        /// Whether there is a playback device, and its volume.
        device: bool,
        level: f32,
        muted: bool,
        /// The call that fails, in the harness's words.
        fail: String,
        /// Process id, level, muted.
        sessions: Vec<(u32, f32, bool)>,
        processes: HashMap<u32, String>,
        windows: HashMap<isize, Window>,
        foreground: isize,
        shell: isize,
        desktop: isize,
        /// How many SendInput calls there were, and the ones Windows refuses: (which call, how many of its events
        /// it takes all the same).
        sends: usize,
        refused: Vec<(usize, u32)>,
        /// What was done to the PC and what was written to stdout, in order, in the golden file's words.
        did: Vec<String>,
    }

    type Pc = Rc<RefCell<World>>;

    fn float(bits: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(bits, 16).unwrap())
    }

    fn four(numbers: &str) -> Option<Rect> {
        if numbers == "-" {
            return None;
        }
        let n: Vec<i32> = numbers.split(',').map(|n| n.parse().unwrap()).collect();
        Some(Rect {
            left: n[0],
            top: n[1],
            right: n[2],
            bottom: n[3],
        })
    }

    impl World {
        /// One "world" line of the golden file, without that word.
        fn becomes(&mut self, about: &str) {
            let (what, rest) = about.split_once(' ').unwrap_or((about, ""));
            match what {
                "device" => self.device = rest == "1",
                "endpoint" => {
                    let (level, muted) = rest.split_once(' ').unwrap();
                    self.level = float(level);
                    self.muted = muted == "1";
                }
                "sessions" => {
                    self.sessions = rest
                        .split(' ')
                        .filter(|session| !session.is_empty())
                        .map(|session| {
                            let part: Vec<&str> = session.split(':').collect();
                            (part[0].parse().unwrap(), float(part[1]), part[2] == "1")
                        })
                        .collect();
                }
                "process" => match rest.split_once(' ') {
                    Some((pid, name)) => {
                        self.processes.insert(pid.parse().unwrap(), name.into());
                    }
                    None => {
                        self.processes.remove(&rest.parse().unwrap());
                    }
                },
                "fail" => self.fail = rest.into(),
                "foreground" => self.foreground = rest.parse().unwrap(),
                "shell" => self.shell = rest.parse().unwrap(),
                "desktop" => self.desktop = rest.parse().unwrap(),
                "window" => {
                    let part: Vec<&str> = rest.splitn(5, ' ').collect();
                    self.windows.insert(
                        part[0].parse().unwrap(),
                        Window {
                            pid: part[1].parse().unwrap(),
                            rect: four(part[2]),
                            monitor: four(part[3]),
                            class: part.get(4).unwrap_or(&"").to_string(),
                        },
                    );
                }
                other => panic!("an unknown line about the made-up PC: {other}"),
            }
        }
    }

    struct FakeKeyboard(Pc);

    impl Keyboard for FakeKeyboard {
        /// The harness's made-up scan code.
        fn scan_code(&mut self, vk: u16) -> u16 {
            vk * 3 + 1
        }

        fn send(&mut self, events: &[KeyEvent]) -> Result<(), SendFailure> {
            let mut pc = self.0.borrow_mut();
            let call = pc.sends;
            pc.sends += 1;
            let events: Vec<String> = events
                .iter()
                .map(|event| format!("{}/{}/{}", event.vk, event.scan, event.flags))
                .collect();
            let refused = pc.refused.iter().find(|(refused, _)| *refused == call);
            if let Some(&(_, sent)) = refused {
                pc.did.push(format!("send {} refused", events.join(" ")));
                return Err(SendFailure {
                    sent,
                    why: "Windows said no".into(),
                });
            }
            pc.did.push(format!("send {}", events.join(" ")));
            Ok(())
        }

        fn wait(&mut self, ms: u32) {
            self.0.borrow_mut().did.push(format!("wait {ms}"));
        }

        fn post(&mut self, window: isize, message: u32, wparam: usize, lparam: isize) {
            let posted = format!("post {window} {message} {wparam} {lparam}");
            self.0.borrow_mut().did.push(posted);
        }

        fn scan_batteries(&mut self) {
            self.0.borrow_mut().did.push("batteries".into());
        }
    }

    struct FakeMixer(Pc);

    #[derive(Clone, Copy)]
    enum FakeVolume {
        Endpoint,
        Session(usize),
    }

    fn gone(what: &str) -> Failure {
        Failure(format!("{what} failed"))
    }

    impl FakeMixer {
        fn fails(&self, what: &str) -> Result<(), Failure> {
            if self.0.borrow().fail == what {
                return Err(gone(what));
            }
            Ok(())
        }

        fn device(&self) -> Result<(), Failure> {
            if !self.0.borrow().device {
                return Err(Failure("Element not found".into()));
            }
            Ok(())
        }
    }

    impl Mixer for FakeMixer {
        type Session = usize;
        type Volume = FakeVolume;

        fn endpoint(&mut self) -> Result<FakeVolume, Failure> {
            self.device()?;
            Ok(FakeVolume::Endpoint)
        }

        fn sessions(&mut self) -> Result<Vec<(u32, usize)>, Failure> {
            self.device()?;
            self.fails("sessions")?;
            let pc = self.0.borrow();
            Ok(pc
                .sessions
                .iter()
                .enumerate()
                .map(|(index, session)| (session.0, index))
                .collect())
        }

        fn process_name(&mut self, pid: u32) -> Option<String> {
            assert_ne!(
                pid, 0,
                "process 0 is Windows' own sounds: it is never asked for"
            );
            self.0.borrow().processes.get(&pid).cloned()
        }

        fn session_volume(&mut self, session: &usize) -> Result<FakeVolume, Failure> {
            Ok(FakeVolume::Session(*session))
        }

        fn level(&mut self, volume: &FakeVolume) -> Result<f32, Failure> {
            match *volume {
                FakeVolume::Endpoint => {
                    self.fails("endpoint-level")?;
                    Ok(self.0.borrow().level)
                }
                FakeVolume::Session(index) => {
                    self.fails("session-level")?;
                    Ok(self.0.borrow().sessions[index].1)
                }
            }
        }

        fn muted(&mut self, volume: &FakeVolume) -> Result<bool, Failure> {
            match *volume {
                FakeVolume::Endpoint => {
                    self.fails("endpoint-mute")?;
                    Ok(self.0.borrow().muted)
                }
                FakeVolume::Session(index) => Ok(self.0.borrow().sessions[index].2),
            }
        }

        fn set_level(&mut self, volume: &FakeVolume, level: f32) -> Result<(), Failure> {
            let bits = level.to_bits();
            match *volume {
                FakeVolume::Endpoint => {
                    self.fails("endpoint-set")?;
                    let mut pc = self.0.borrow_mut();
                    pc.level = level;
                    pc.did.push(format!("mix endpoint level {bits:08x}"));
                }
                FakeVolume::Session(index) => {
                    let mut pc = self.0.borrow_mut();
                    pc.sessions[index].1 = level;
                    pc.did.push(format!("mix session {index} level {bits:08x}"));
                }
            }
            Ok(())
        }

        fn set_muted(&mut self, volume: &FakeVolume, muted: bool) -> Result<(), Failure> {
            let mute = u8::from(muted);
            match *volume {
                FakeVolume::Endpoint => {
                    let mut pc = self.0.borrow_mut();
                    pc.muted = muted;
                    pc.did.push(format!("mix endpoint mute {mute}"));
                }
                FakeVolume::Session(index) => {
                    self.fails("session-set")?;
                    let mut pc = self.0.borrow_mut();
                    pc.sessions[index].2 = muted;
                    pc.did.push(format!("mix session {index} mute {mute}"));
                }
            }
            Ok(())
        }
    }

    struct FakeDesktop(Pc);

    impl Desktop for FakeDesktop {
        fn foreground(&mut self) -> isize {
            self.0.borrow().foreground
        }

        fn shell_window(&mut self) -> isize {
            self.0.borrow().shell
        }

        fn desktop_window(&mut self) -> isize {
            self.0.borrow().desktop
        }

        fn window_rect(&mut self, window: isize) -> Option<Rect> {
            self.0.borrow().windows.get(&window)?.rect
        }

        fn monitor_rect(&mut self, window: isize) -> Option<Rect> {
            self.0.borrow().windows.get(&window)?.monitor
        }

        fn process_id(&mut self, window: isize) -> u32 {
            self.0.borrow().windows.get(&window).map_or(0, |w| w.pid)
        }

        fn process_name(&mut self, pid: u32) -> Option<String> {
            self.0.borrow().processes.get(&pid).cloned()
        }

        fn class_name(&mut self, window: isize) -> String {
            let pc = self.0.borrow();
            pc.windows
                .get(&window)
                .map_or(String::new(), |w| w.class.clone())
        }
    }

    /// The key sender on a made-up PC.
    struct Deck {
        pc: Pc,
        volumes: Mutex<Volumes>,
        foreground: Foreground,
        /// What went to stderr.
        failures: Rc<RefCell<Vec<String>>>,
    }

    impl Deck {
        fn new() -> Self {
            Self {
                pc: Pc::default(),
                volumes: Mutex::default(),
                foreground: Foreground::default(),
                failures: Rc::default(),
            }
        }

        /// A PC with a playback device at this volume.
        fn with_sound(level: f32) -> Self {
            let deck = Self::new();
            deck.pc.borrow_mut().device = true;
            deck.pc.borrow_mut().level = level;
            deck
        }

        fn world(&self, about: &str) {
            self.pc.borrow_mut().becomes(about);
        }

        /// What was done and said since this was last asked.
        fn did(&self) -> Vec<String> {
            std::mem::take(&mut self.pc.borrow_mut().did)
        }

        /// A line from stdin: what it made the key sender do and say.
        fn line(&self, line: &str) -> Vec<String> {
            let (said, failures) = (self.pc.clone(), self.failures.clone());
            let mut say = |line: &str| said.borrow_mut().did.push(format!("out {line}"));
            let mut failed = |why: String| failures.borrow_mut().push(why);
            handle_line(
                line,
                &mut FakeKeyboard(self.pc.clone()),
                &mut FakeMixer(self.pc.clone()),
                &self.volumes,
                &mut Voice {
                    say: &mut say,
                    failed: &mut failed,
                },
            );
            self.did()
        }

        /// One look by the volume thread ("volume", "apps") or the foreground thread ("foreground").
        fn poll(&mut self, what: &str) -> Vec<String> {
            let (said, failures) = (self.pc.clone(), self.failures.clone());
            let mut say = |line: &str| said.borrow_mut().did.push(format!("out {line}"));
            let mut failed = |why: String| failures.borrow_mut().push(why);
            let mut mixer = FakeMixer(self.pc.clone());
            match what {
                "volume" => lock(&self.volumes).report_system(&mut mixer, &mut say, &mut failed),
                "apps" => lock(&self.volumes).report_apps(&mut mixer, &mut say, &mut failed),
                "foreground" => self
                    .foreground
                    .report(&mut FakeDesktop(self.pc.clone()), &mut say),
                other => panic!("an unknown look: {other}"),
            }
            self.did()
        }
    }

    /// The replies among what was done: "ok", "err ...".
    fn replies(did: &[String]) -> Vec<&str> {
        did.iter()
            .filter(|line| *line == "out ok" || line.starts_with("out err"))
            .map(String::as_str)
            .collect()
    }

    // ---------- against the script ----------

    /// Whether a line of the golden file says what to do (and not what the script then did).
    fn is_a_step(line: &str) -> bool {
        ["deck ", "world ", "poll ", "in [", "in! ["]
            .iter()
            .any(|start| line.starts_with(start))
    }

    fn bracketed<'a>(line: &'a str, start: &str) -> Option<&'a str> {
        line.strip_prefix(start)?.strip_suffix(']')
    }

    /// That a command failed is the script's; the words after "err" are not.
    fn without_the_words(did: &[String]) -> Vec<String> {
        did.iter()
            .map(|line| match line.starts_with("out err") {
                true => "out err".to_string(),
                false => line.clone(),
            })
            .collect()
    }

    #[test]
    fn the_key_sender_does_and_says_what_the_script_does_on_every_golden_line() {
        let mut lines = GOLDEN
            .lines()
            .skip_while(|line| !line.starts_with("deck "))
            .map(|line| line.replace('\u{2400}', "\0"))
            .peekable();
        let mut deck = Deck::new();
        let mut name = String::new();
        let (mut decks, mut commands, mut refused, mut looks) = (0, 0, 0, 0);
        while let Some(line) = lines.next() {
            let mut expected = Vec::new();
            while let Some(next) = lines.next_if(|next| !is_a_step(next)) {
                expected.push(next);
            }
            let at = format!("deck {name}, after {line:?}");
            if let Some(new) = line.strip_prefix("deck ") {
                deck = Deck::new();
                name = new.to_string();
                decks += 1;
                assert!(expected.is_empty(), "{at}");
            } else if let Some(about) = line.strip_prefix("world ") {
                deck.world(about);
                assert!(expected.is_empty(), "{at}");
            } else if let Some(what) = line.strip_prefix("poll ") {
                assert_eq!(deck.poll(what), expected, "{at}");
                looks += 1;
            } else if let Some(input) = bracketed(&line, "in! [") {
                // The script pressed a key code that is no key. Here that is one "err", and nothing is pressed.
                let did = deck.line(input);
                assert!(
                    matches!(did.as_slice(), [only] if only.starts_with("out err ")),
                    "{at}: {did:?}"
                );
                refused += 1;
            } else if let Some(input) = bracketed(&line, "in [") {
                assert_eq!(
                    without_the_words(&deck.line(input)),
                    without_the_words(&expected),
                    "{at}"
                );
                commands += 1;
            } else {
                panic!("{at}: not a line this test knows");
            }
        }
        // All of the file was there to be compared.
        assert_eq!((decks, refused), (10, 15));
        assert!(commands > 900 && looks > 1000, "{commands} {looks}");
        assert!(deck.failures.borrow().is_empty());
    }

    #[test]
    fn the_extended_keys_are_exactly_the_scripts() {
        let mut keys = 0;
        for line in GOLDEN.lines().filter(|line| line.starts_with("key ")) {
            let n: Vec<u32> = line[4..].split(' ').map(|n| n.parse().unwrap()).collect();
            let vk = n[0] as u16;
            let flags = (key_event(vk, false, 0).flags, key_event(vk, true, 0).flags);
            assert_eq!(flags, (n[1], n[2]), "{line}");
            keys += 1;
        }
        assert_eq!(keys, 254);
    }

    #[test]
    fn a_window_fills_its_screen_exactly_when_the_script_says_so() {
        let mut cases = 0;
        for line in GOLDEN.lines().filter(|line| line.starts_with("fills ")) {
            let n: Vec<i32> = line[6..].split(' ').map(|n| n.parse().unwrap()).collect();
            let rect = |n: &[i32]| Rect {
                left: n[0],
                top: n[1],
                right: n[2],
                bottom: n[3],
            };
            assert_eq!(covers(rect(&n[0..4]), rect(&n[4..8])), n[8] == 1, "{line}");
            cases += 1;
        }
        assert_eq!(cases, 90);
    }

    // ---------- the lines from stdin ----------

    #[test]
    fn deck_takes_no_arguments() {
        assert_eq!(parse_args(std::iter::empty()), Ok(()));
        let extra = parse_args(["--bands".to_string()].into_iter());
        assert_eq!(
            extra,
            Err("unexpected argument \"--bands\" after deck".into())
        );
    }

    fn command(line: &str) -> Command {
        parse_command(line)
            .unwrap_or_else(|| panic!("{line:?} is a command"))
            .unwrap_or_else(|why| panic!("{line:?} can be done: {why}"))
    }

    #[test]
    fn each_command_is_read_as_the_script_reads_it() {
        assert_eq!(command("K 17,16,65"), Command::Keys(vec![17, 16, 65]));
        assert_eq!(command("K  17 , 65 "), Command::Keys(vec![17, 65]));
        assert_eq!(command("T SGk="), Command::Text(vec![0x48, 0x69]));
        assert_eq!(command("T "), Command::Text(vec![]));
        assert_eq!(command("V 50"), Command::Volume(50));
        assert_eq!(command("V -5"), Command::Volume(-5));
        assert_eq!(command("V 1000"), Command::Volume(1000));
        assert_eq!(command("M"), Command::Mute);
        assert_eq!(command("S"), Command::ScreensOff);
        assert_eq!(command("B"), Command::Batteries);
        let app_volume = |percent, process: &str| Command::AppVolume {
            percent,
            process: process.into(),
        };
        assert_eq!(command("AV 40 Discord"), app_volume(40, "Discord"));
        // The process is everything after the second space.
        assert_eq!(command("AV 40 My Game "), app_volume(40, "My Game "));
        assert_eq!(command("AV 40 "), app_volume(40, ""));
        assert_eq!(command("AM My Game"), Command::AppMute("My Game".into()));
        assert_eq!(command("AM "), Command::AppMute(String::new()));
        let watch =
            |apps: &[&str]| Command::Watch(apps.iter().map(|app| app.to_string()).collect());
        assert_eq!(command("W Discord,My Game"), watch(&["Discord", "My Game"]));
    }

    #[test]
    fn empty_names_are_dropped_from_the_watch_list() {
        let watch =
            |apps: &[&str]| Command::Watch(apps.iter().map(|app| app.to_string()).collect());
        assert_eq!(
            command("W ,Discord,,Spotify,"),
            watch(&["Discord", "Spotify"])
        );
        assert_eq!(command("W "), watch(&[]));
        assert_eq!(command("W ,,"), watch(&[]));
        // A space is a name like any other, as in the script.
        assert_eq!(command("W a, b"), watch(&["a", " b"]));
    }

    #[test]
    fn a_line_that_is_not_a_command_is_not_one() {
        for line in [
            "", " ", "X", "ok", "err no", "K", "T", "V", "W", "AV", "AM", "k 65", " K 65", "K65",
            "K\t65", "M ", " M", "m", "MM", "S ", "s", "B ", "b", "BB", "vol 50 0", "AX 1 2",
        ] {
            assert_eq!(parse_command(line), None, "{line:?}");
        }
    }

    #[test]
    fn a_command_that_cannot_be_read_is_an_error() {
        for line in [
            "K ",
            "K abc",
            "K 65,",
            "K ,65",
            "K 65,,66",
            "K 0x41",
            "K 6 5",
            "K 65.0",
            "K 99999999999999999999",
            "T SGk",
            "T S*k=",
            "T ====",
            "V ",
            "V abc",
            "V 50%",
            "V 2147483648",
            "AV ",
            "AV 50",
            "AV x notepad",
            "AV  50 notepad",
        ] {
            assert!(matches!(parse_command(line), Some(Err(_))), "{line:?}");
        }
    }

    #[test]
    fn a_key_code_that_is_no_key_is_refused_and_nothing_is_pressed() {
        for line in [
            "K 0",
            "K 255",
            "K 256",
            "K 65601",
            "K -1",
            "K 17,0",
            "K 0,65",
            "K 17,999,65",
        ] {
            let did = Deck::new().line(line);
            assert!(
                matches!(did.as_slice(), [only] if only.starts_with("out err key code ")),
                "{line}: {did:?}"
            );
        }
        assert_eq!(
            Deck::new().line("K 17,999,65"),
            ["out err key code 999 is out of range (1-254)"]
        );
        // The first and the last key there is.
        assert_eq!(command("K 1,254"), Command::Keys(vec![1, 254]));
    }

    #[test]
    fn numbers_are_read_as_dotnet_reads_them() {
        assert_eq!(parse_int("65"), Ok(65));
        assert_eq!(parse_int(" \t65 \r"), Ok(65));
        assert_eq!(parse_int("+65"), Ok(65));
        assert_eq!(parse_int("-65"), Ok(-65));
        assert_eq!(parse_int("0065"), Ok(65));
        assert_eq!(parse_int("65\0\0"), Ok(65));
        assert_eq!(parse_int("2147483647"), Ok(i32::MAX));
        assert_eq!(parse_int("-2147483648"), Ok(i32::MIN));
        for bad in [
            "",
            " ",
            "+",
            "-",
            "6 5",
            "65.0",
            "1e2",
            "0x41",
            "+ 65",
            "++65",
            "65+",
            "65\0 ",
            "\u{a0}65",
            "2147483648",
            "-2147483649",
            "99999999999999999999",
        ] {
            assert!(parse_int(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn base64_is_read_as_dotnet_reads_it() {
        assert_eq!(decode_base64("SGkh"), Ok(b"Hi!".to_vec()));
        assert_eq!(decode_base64("SGk="), Ok(b"Hi".to_vec()));
        assert_eq!(decode_base64("SA=="), Ok(b"H".to_vec()));
        assert_eq!(decode_base64(""), Ok(vec![]));
        // Spaces anywhere, also between the two "=".
        assert_eq!(decode_base64(" S G\tk = "), Ok(b"Hi".to_vec()));
        assert_eq!(decode_base64("SA= ="), Ok(b"H".to_vec()));
        // .NET takes "==" after three characters too, and gives one byte.
        assert_eq!(decode_base64("SGk=="), Ok(vec![0x1A]));
        for bad in [
            "S", "SG", "SGk", "SGkhS", "=", "==", "S=", "SG=", "S===", "SG=k", "SGk=SGk=", "SGk-",
            "SGk_", "SGk=\0",
        ] {
            assert!(decode_base64(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bytes_that_are_not_utf8_become_the_replacement_character_as_in_dotnet() {
        const BAD: u16 = 0xFFFD;
        assert_eq!(decode_utf8(b"Hi"), [0x48, 0x69]);
        assert_eq!(
            decode_utf8("é€😀".as_bytes()),
            [0xE9, 0x20AC, 0xD83D, 0xDE00]
        );
        // Cut short: one for the piece, and what follows is read as it is.
        assert_eq!(decode_utf8(&[0xE2, 0x82]), [BAD]);
        assert_eq!(decode_utf8(&[0xE2, 0x82, 0x41]), [BAD, 0x41]);
        assert_eq!(decode_utf8(&[0xF0, 0x9F, 0x98, 0x41]), [BAD, 0x41]);
        // Bytes that can't start a character: one each.
        assert_eq!(decode_utf8(&[0x80, 0xC0, 0xC1, 0xF5, 0xFF]), [BAD; 5]);
        // A first and second byte that can't go together are one piece in .NET, and the third byte another.
        assert_eq!(decode_utf8(&[0xE0, 0x80, 0xAF]), [BAD, BAD]);
        assert_eq!(decode_utf8(&[0xED, 0xA0, 0x80]), [BAD, BAD]);
        assert_eq!(decode_utf8(&[0xF4, 0x90, 0x80, 0x80]), [BAD, BAD, BAD]);
        // The byte order mark is a character like any other.
        assert_eq!(decode_utf8(&[0xEF, 0xBB, 0xBF, 0x41]), [0xFEFF, 0x41]);
    }

    #[test]
    fn stdin_is_cut_into_lines_at_carriage_returns_too() {
        let lines = |read: &str| lines_of(read.as_bytes());
        assert_eq!(lines("K 65\n"), ["K 65"]);
        assert_eq!(lines("K 65\r\n"), ["K 65"]);
        assert_eq!(lines("M\rM\n"), ["M", "M"]);
        assert_eq!(lines("M\r\rB\r\n"), ["M", "", "B"]);
        assert_eq!(lines("\n"), [""]);
        // The last line before stdin closed, without a line end.
        assert_eq!(lines("B"), ["B"]);
        assert_eq!(lines_of(b"W caf\xC3\xA9\n"), ["W café"]);
        assert_eq!(lines_of(b"W \xFF\n"), ["W \u{fffd}"]);
    }

    // ---------- keys ----------

    #[test]
    fn a_combo_goes_down_at_once_and_comes_up_key_first_then_the_modifiers_in_reverse() {
        // Ctrl+Shift+Delete. Delete is an extended key.
        let event = |vk: u16, flags: u32| KeyEvent {
            vk,
            scan: vk + 0x100,
            flags,
        };
        assert_eq!(
            combo_steps(&[0x11, 0x10, 0x2E], |vk| vk + 0x100),
            [
                Step::Send(vec![event(0x11, 0), event(0x10, 0), event(0x2E, 1)]),
                Step::Wait(30),
                Step::Send(vec![event(0x2E, 3)]),
                Step::Wait(30),
                Step::Send(vec![event(0x10, 2), event(0x11, 2)]),
            ]
        );
        // One key: down, 30 ms, up, and nothing after it.
        assert_eq!(
            combo_steps(&[0x41], |vk| vk + 0x100),
            [
                Step::Send(vec![event(0x41, 0)]),
                Step::Wait(30),
                Step::Send(vec![event(0x41, 2)]),
            ]
        );
        assert_eq!(combo_steps(&[], |_| 0), []);
    }

    #[test]
    fn text_is_typed_one_utf16_unit_at_a_time_as_unicode_key_pairs() {
        // "aé😀" as UTF-8 in base64. The emoji is a surrogate pair: two units, each down and up.
        let units = decode_text("YcOp8J+YgA==").unwrap();
        assert_eq!(units, [0x61, 0xE9, 0xD83D, 0xDE00]);
        let pair = |unit: u16| {
            let event = |flags| KeyEvent {
                vk: 0,
                scan: unit,
                flags,
            };
            Step::Send(vec![event(4), event(6)])
        };
        assert_eq!(
            text_steps(&units),
            [pair(0x61), pair(0xE9), pair(0xD83D), pair(0xDE00)]
        );
        assert_eq!(text_steps(&[]), []);
        assert_eq!(
            Deck::new().line("T YcOp"),
            ["send 0/97/4 0/97/6", "send 0/233/4 0/233/6", "out ok"]
        );
    }

    #[test]
    fn keys_that_went_down_are_let_go_of_even_when_windows_refuses_a_step() {
        let refusing = |refused: (usize, u32)| {
            let deck = Deck::new();
            deck.pc.borrow_mut().refused = vec![refused];
            deck.line("K 17,65")
        };
        // The key's own release is refused: the modifier is still let go of.
        assert_eq!(
            refusing((1, 0)),
            [
                "send 17/52/0 65/196/0",
                "wait 30",
                "send 65/196/2 refused",
                "wait 30",
                "send 17/52/2",
                "out err Windows said no"
            ]
        );
        // Windows took one of the two keys going down: both are let go of.
        assert_eq!(
            refusing((0, 1)),
            [
                "send 17/52/0 65/196/0 refused",
                "wait 30",
                "send 65/196/2",
                "wait 30",
                "send 17/52/2",
                "out err Windows said no"
            ]
        );
        // Nothing went down, so nothing is let go of.
        assert_eq!(
            refusing((0, 0)),
            ["send 17/52/0 65/196/0 refused", "out err Windows said no"]
        );
    }

    #[test]
    fn typing_stops_at_the_first_character_windows_refuses() {
        let deck = Deck::new();
        deck.pc.borrow_mut().refused = vec![(1, 0)];
        assert_eq!(
            deck.line("T YWJj"),
            [
                "send 0/97/4 0/97/6",
                "send 0/98/4 0/98/6 refused",
                "out err Windows said no"
            ]
        );
    }

    #[test]
    fn the_screens_go_off_600_ms_after_the_command() {
        assert_eq!(
            Deck::new().line("S"),
            ["wait 600", "post 65535 274 61808 2", "out ok"]
        );
        assert_eq!(
            (HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER, MONITOR_OFF),
            (0xFFFF, 0x0112, 0xF170, 2)
        );
    }

    #[test]
    fn a_battery_read_is_asked_for_and_not_waited_for() {
        // The command only tells the battery thread. Its "ok" does not wait for the devices.
        assert_eq!(Deck::new().line("B"), ["batteries", "out ok"]);
    }

    // ---------- replies ----------

    #[test]
    fn every_command_gets_exactly_one_reply_and_no_other_line_gets_any() {
        let deck = Deck::with_sound(0.5);
        deck.world("process 7 Discord");
        deck.world("sessions 7:3f000000:0");
        // Commands that work, commands that fail, and lines that are no commands: deck.js counts on one reply
        // for each of the first two kinds, in order, and none for the third.
        let lines = [
            ("K 17,65", "ok"),
            ("K 999", "err"),
            ("K nonsense", "err"),
            ("", ""),
            ("T SGk=", "ok"),
            ("T !", "err"),
            ("hello", ""),
            ("V 30", "ok"),
            ("V x", "err"),
            ("V", ""),
            ("M", "ok"),
            ("M ", ""),
            ("AV 20 Discord", "ok"),
            ("AV 20 Nothing", "ok"),
            ("AV 20", "err"),
            ("AM Discord", "ok"),
            ("AM Nothing", "ok"),
            ("W Discord,Nothing", "ok"),
            ("W", ""),
            ("S", "ok"),
            ("B", "ok"),
            ("b", ""),
        ];
        for (line, reply) in lines {
            let did = deck.line(line);
            let replies = replies(&did);
            match reply {
                "" => assert!(did.is_empty(), "{line:?}: {did:?}"),
                "ok" => assert_eq!(replies, ["out ok"], "{line:?}"),
                _ => {
                    assert!(
                        matches!(replies.as_slice(), [one] if one.starts_with("out err ")),
                        "{line:?}: {did:?}"
                    );
                    assert_eq!(did.len(), 1, "{line:?}: a command that failed did nothing");
                }
            }
            // The reply is the last thing said: what the command changed is told before it.
            assert_eq!(did.last().map(String::as_str), replies.last().copied());
        }
    }

    #[test]
    fn without_a_playback_device_the_volume_commands_fail_and_the_rest_works() {
        let deck = Deck::new();
        for line in ["V 50", "M", "AV 50 notepad", "AM notepad"] {
            assert_eq!(deck.line(line), ["out err Element not found"], "{line}");
        }
        assert_eq!(deck.line("W notepad"), ["out avol notepad - 0", "out ok"]);
        assert_eq!(deck.line("K 65").last().unwrap(), "out ok");
    }

    #[test]
    fn a_reply_is_one_line() {
        let mut say = Vec::new();
        let mut failed = |_: String| {};
        struct Broken;
        impl Keyboard for Broken {
            fn scan_code(&mut self, _: u16) -> u16 {
                0
            }
            fn send(&mut self, _: &[KeyEvent]) -> Result<(), SendFailure> {
                Err(SendFailure {
                    sent: 0,
                    why: "first line\r\nsecond line".into(),
                })
            }
            fn wait(&mut self, _: u32) {}
            fn post(&mut self, _: isize, _: u32, _: usize, _: isize) {}
            fn scan_batteries(&mut self) {}
        }
        handle_line(
            "K 65",
            &mut Broken,
            &mut FakeMixer(Pc::default()),
            &Mutex::default(),
            &mut Voice {
                say: &mut |line| say.push(line.to_string()),
                failed: &mut failed,
            },
        );
        assert_eq!(say, ["err first line  second line"]);
    }

    // ---------- volume ----------

    #[test]
    fn a_volume_is_rounded_to_the_even_neighbour_at_a_half_as_the_script_does() {
        // 12.5 and 37.5 are exact as floats.
        assert_eq!(percent_of(0.125), 12);
        assert_eq!(percent_of(0.375), 38);
        assert_eq!(percent_of(0.625), 62);
        assert_eq!(percent_of(0.875), 88);
        assert_eq!(percent_of(0.0), 0);
        assert_eq!(percent_of(1.0), 100);
        // The product is made as a float, as in the script: 0.025 * 100 is 2.5 as a float, which goes to 2, and a
        // little more than 2.5 as a double, which would go to 3.
        assert_eq!(0.025f32 * 100.0, 2.5);
        assert!(f64::from(0.025f32) * 100.0 > 2.5);
        assert_eq!(percent_of(0.025), 2);
        assert_eq!(percent_of(0.015), 2);
        assert_eq!(volume_text(Some((0.425, true))), "42 1");
        assert_eq!(volume_text(None), "- 0");
        // The other way: a percentage as the mixer takes it.
        assert_eq!(level_of(30), 0.3);
        assert_eq!(level_of(-5), 0.0);
        assert_eq!(level_of(1000), 1.0);
        for percent in 0..=100 {
            assert_eq!(percent_of(level_of(percent)), percent);
        }
    }

    #[test]
    fn the_system_volume_is_told_once_and_again_when_it_changes() {
        let mut deck = Deck::with_sound(0.5);
        assert_eq!(deck.poll("volume"), ["out vol 50 0"]);
        assert_eq!(deck.poll("volume"), [] as [&str; 0]);
        // Changed elsewhere, by less than a percent: nothing to tell.
        deck.pc.borrow_mut().level = 0.502;
        assert_eq!(deck.poll("volume"), [] as [&str; 0]);
        deck.pc.borrow_mut().muted = true;
        assert_eq!(deck.poll("volume"), ["out vol 50 1"]);
        // Set from here: told at once, before the "ok", and not again by the next look.
        assert_eq!(
            deck.line("V 30"),
            [
                "mix endpoint level 3e99999a",
                "mix endpoint mute 0",
                "out vol 30 0",
                "out ok"
            ]
        );
        assert_eq!(deck.poll("volume"), [] as [&str; 0]);
        // Setting it to what it is tells nothing.
        assert_eq!(replies(&deck.line("V 30")), ["out ok"]);
        // 0 does not unmute, and does not mute either.
        assert_eq!(
            deck.line("V 0"),
            ["mix endpoint level 00000000", "out vol 0 0", "out ok"]
        );
    }

    #[test]
    fn the_device_going_away_is_told_once_and_written_to_stderr() {
        let mut deck = Deck::with_sound(0.5);
        assert_eq!(deck.poll("volume"), ["out vol 50 0"]);
        deck.world("device 0");
        assert_eq!(deck.poll("volume"), ["out vol - 0"]);
        assert_eq!(deck.poll("volume"), [] as [&str; 0]);
        assert_eq!(
            deck.failures.borrow()[0],
            "the system volume can't be read: Element not found"
        );
        deck.world("device 1");
        assert_eq!(deck.poll("volume"), ["out vol 50 0"]);
    }

    #[test]
    fn mute_toggles_from_what_it_is() {
        let deck = Deck::with_sound(0.5);
        assert_eq!(
            deck.line("M"),
            ["mix endpoint mute 1", "out vol 50 1", "out ok"]
        );
        assert_eq!(
            deck.line("M"),
            ["mix endpoint mute 0", "out vol 50 0", "out ok"]
        );
        // A volume above 0 unmutes.
        deck.line("M");
        assert_eq!(
            deck.line("V 60"),
            [
                "mix endpoint level 3f19999a",
                "mix endpoint mute 0",
                "out vol 60 0",
                "out ok"
            ]
        );
    }

    /// Discord with two sessions (the second one muted), Spotify with one, and Windows' own sounds.
    fn with_apps() -> Deck {
        let deck = Deck::with_sound(0.8);
        for about in [
            "process 100 Discord",
            "process 101 Discord",
            "process 200 Spotify",
            "sessions 0:3f800000:0 100:3f000000:0 200:3e800000:0 101:3f666666:1",
        ] {
            deck.world(about);
        }
        deck
    }

    #[test]
    fn the_watch_list_is_replaced_and_every_app_on_it_is_told_at_once() {
        let mut deck = with_apps();
        // Nothing is watched at the start.
        assert_eq!(deck.poll("apps"), [] as [&str; 0]);
        assert_eq!(
            deck.line("W Discord,,Nothing"),
            ["out avol Discord 50 0", "out avol Nothing - 0", "out ok"]
        );
        assert_eq!(deck.poll("apps"), [] as [&str; 0]);
        // The same list again: what was said is forgotten, so all of it is said again.
        assert_eq!(
            deck.line("W Discord,,Nothing"),
            ["out avol Discord 50 0", "out avol Nothing - 0", "out ok"]
        );
        // Another list: the old apps are not told about any more.
        assert_eq!(deck.line("W Spotify"), ["out avol Spotify 25 0", "out ok"]);
        deck.world("sessions 100:3e800000:0 200:3e800000:1");
        assert_eq!(deck.poll("apps"), ["out avol Spotify 25 1"]);
        // An empty list: nothing is watched.
        assert_eq!(deck.line("W "), ["out ok"]);
        deck.world("sessions 200:3f000000:0");
        assert_eq!(deck.poll("apps"), [] as [&str; 0]);
    }

    #[test]
    fn an_app_is_told_about_once_whatever_its_case() {
        let deck = with_apps();
        assert_eq!(
            deck.line("W discord,DISCORD,Discord"),
            ["out avol discord 50 0", "out ok"]
        );
    }

    #[test]
    fn an_apps_volume_is_told_only_when_it_changes() {
        let mut deck = with_apps();
        deck.line("W Discord,Spotify");
        assert_eq!(deck.poll("apps"), [] as [&str; 0]);
        // The first session is the one that counts.
        deck.world("sessions 100:3f000000:0 200:3e800000:0 101:3e800000:0");
        assert_eq!(deck.poll("apps"), [] as [&str; 0]);
        deck.world("sessions 100:3f000000:1 200:3e800000:0");
        assert_eq!(deck.poll("apps"), ["out avol Discord 50 1"]);
        // The app closes, and opens again.
        deck.world("sessions 100:3f000000:1");
        assert_eq!(deck.poll("apps"), ["out avol Spotify - 0"]);
        assert_eq!(deck.poll("apps"), [] as [&str; 0]);
        deck.world("sessions 100:3f000000:1 200:3e800000:0");
        assert_eq!(deck.poll("apps"), ["out avol Spotify 25 0"]);
    }

    #[test]
    fn an_apps_volume_is_set_on_all_its_sessions_whatever_the_case_of_its_name() {
        let deck = with_apps();
        deck.line("W Discord");
        assert_eq!(
            deck.line("AV 40 DISCORD"),
            [
                "mix session 1 level 3ecccccd",
                "mix session 1 mute 0",
                "mix session 3 level 3ecccccd",
                "mix session 3 mute 0",
                "out avol Discord 40 0",
                "out ok"
            ]
        );
        // 0 does not unmute. The name has no ".exe".
        assert_eq!(
            deck.line("AV 0 discord"),
            [
                "mix session 1 level 00000000",
                "mix session 3 level 00000000",
                "out avol Discord 0 0",
                "out ok"
            ]
        );
        assert_eq!(deck.line("AV 40 discord.exe"), ["out ok"]);
        // Windows' own sounds belong to no app.
        assert_eq!(deck.line("AV 40 "), ["out ok"]);
    }

    #[test]
    fn an_apps_mute_toggles_from_its_first_session() {
        let deck = with_apps();
        deck.line("W Discord");
        // The first session is not muted, the second one is: both get muted.
        assert_eq!(
            deck.line("AM discord"),
            [
                "mix session 1 mute 1",
                "mix session 3 mute 1",
                "out avol Discord 50 1",
                "out ok"
            ]
        );
        assert_eq!(
            deck.line("AM discord"),
            [
                "mix session 1 mute 0",
                "mix session 3 mute 0",
                "out avol Discord 50 0",
                "out ok"
            ]
        );
        // An app without a session has nothing to mute.
        assert_eq!(deck.line("AM Nothing"), ["out ok"]);
    }

    #[test]
    fn the_apps_are_looked_at_every_other_time() {
        let due: Vec<bool> = (0..6).map(apps_are_due).collect();
        assert_eq!(due, [true, false, true, false, true, false]);
        assert_eq!(VOLUME_EVERY, Duration::from_millis(250));
        assert_eq!(BATTERIES_EVERY, Duration::from_secs(60));
        assert_eq!(FOREGROUND_EVERY_MS, 2000);
    }

    #[test]
    fn a_make_of_device_that_fails_with_every_scan_is_written_to_stderr_once() {
        let start = Instant::now();
        let logitech = "Logitech batteries: a report of 3 bytes is too short (byte 3 is read)";
        let razer = "Razer batteries: the registry key VID_1532&PID_ is too short for a product id";
        let mut log = battery_log(Vec::new());
        // A scan a minute for a day, each taking half a minute itself, which is more than three receivers with
        // nothing paired take. Nothing else fails in between: the PC has a playback device.
        let every = BATTERIES_EVERY + Duration::from_secs(30);
        for scan in 0..1440 {
            tell(&mut log, start + scan * every, logitech);
            // Another make fails too, from the tenth scan on: a line of its own, once.
            if scan >= 10 {
                tell(&mut log, start + scan * every, razer);
            }
        }
        assert_eq!(
            log.lines(),
            [
                format!("edge-native deck: {logitech}"),
                format!("edge-native deck: {razer}")
            ]
        );
        // The receiver was fine for ten minutes, and fails again: that is new.
        let last = start + 1439 * every;
        tell(&mut log, last + Duration::from_secs(600), logitech);
        assert_eq!(log.lines().len(), 3);
        // The other threads' failures keep the 30 seconds they had.
        let mut others = Log::new(Vec::new());
        tell(&mut others, start, "the system volume can't be read: gone");
        tell(
            &mut others,
            start + Duration::from_secs(29),
            "the system volume can't be read: gone",
        );
        tell(
            &mut others,
            start + Duration::from_secs(59),
            "the system volume can't be read: gone",
        );
        assert_eq!(
            others.lines(),
            ["edge-native deck: the system volume can't be read: gone"; 2]
        );
    }

    // ---------- the foreground window ----------

    const SCREEN: Rect = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };

    fn grown(rect: Rect, by: i32) -> Rect {
        Rect {
            left: rect.left - by,
            top: rect.top - by,
            right: rect.right + by,
            bottom: rect.bottom + by,
        }
    }

    #[test]
    fn a_window_fills_its_screen_when_it_covers_it_and_is_at_most_2_pixels_larger() {
        assert!(covers(SCREEN, SCREEN));
        // One pixel over on every side is 2 wider and higher: still a fullscreen window.
        assert!(covers(grown(SCREEN, 1), SCREEN));
        // A maximized window hangs its frame 8 pixels over every edge.
        assert!(!covers(grown(SCREEN, 8), SCREEN));
        assert!(!covers(grown(SCREEN, 2), SCREEN));
        // One pixel short on any side is not covering.
        assert!(!covers(grown(SCREEN, -1), SCREEN));
        for short in [
            Rect { left: 1, ..SCREEN },
            Rect { top: 1, ..SCREEN },
            Rect {
                right: 2559,
                ..SCREEN
            },
            Rect {
                bottom: 1439,
                ..SCREEN
            },
        ] {
            assert!(!covers(short, SCREEN), "{short:?}");
        }
        // 3 wider is too wide, 2 is not.
        assert!(covers(
            Rect {
                right: 2562,
                ..SCREEN
            },
            SCREEN
        ));
        assert!(!covers(
            Rect {
                right: 2563,
                ..SCREEN
            },
            SCREEN
        ));
        // A monitor to the left of the main one.
        let left = Rect {
            left: -1920,
            top: -200,
            right: 0,
            bottom: 880,
        };
        assert!(covers(left, left));
        assert!(!covers(left, SCREEN));
    }

    /// A PC with the shell's window (10), the desktop (20) and a game (30), all as large as the screen.
    fn with_windows() -> Deck {
        let deck = Deck::new();
        for about in [
            "shell 10",
            "desktop 20",
            "process 500 WowClassic",
            "process 501 explorer",
            "window 10 501 0,0,2560,1440 0,0,2560,1440 Progman",
            "window 20 501 0,0,2560,1440 0,0,2560,1440 #32769",
            "window 30 500 0,0,2560,1440 0,0,2560,1440 GxWindowClass",
            "window 31 500 100,100,900,700 0,0,2560,1440 GxWindowClass",
            "window 32 500 - 0,0,2560,1440 NoRect",
            "window 33 500 0,0,2560,1440 - NoMonitor",
            "window 34 777 0,0,2560,1440 0,0,2560,1440 Gone",
        ] {
            deck.world(about);
        }
        deck
    }

    #[test]
    fn the_shell_and_the_desktop_never_fill_the_screen() {
        let deck = with_windows();
        let mut desktop = FakeDesktop(deck.pc.clone());
        assert!(fills_screen(&mut desktop, 30));
        assert!(!fills_screen(&mut desktop, 10));
        assert!(!fills_screen(&mut desktop, 20));
        assert!(!fills_screen(&mut desktop, 31));
        // A window Windows can't measure, or one without a monitor.
        assert!(!fills_screen(&mut desktop, 32));
        assert!(!fills_screen(&mut desktop, 33));
        assert!(!fills_screen(&mut desktop, 99));
    }

    #[test]
    fn the_foreground_window_is_told_when_its_line_changes() {
        let mut deck = with_windows();
        // No window in front: nothing to tell.
        assert_eq!(deck.poll("foreground"), [] as [&str; 0]);
        deck.world("foreground 30");
        assert_eq!(
            deck.poll("foreground"),
            ["out fg WowClassic 1 GxWindowClass"]
        );
        assert_eq!(deck.poll("foreground"), [] as [&str; 0]);
        // Another window of the same kind that gives the same line: nothing new.
        deck.world("window 35 500 0,0,2560,1440 0,0,2560,1440 GxWindowClass");
        deck.world("foreground 35");
        assert_eq!(deck.poll("foreground"), [] as [&str; 0]);
        // The same window stops filling the screen.
        deck.world("window 35 500 0,0,1280,720 0,0,2560,1440 GxWindowClass");
        assert_eq!(
            deck.poll("foreground"),
            ["out fg WowClassic 0 GxWindowClass"]
        );
        deck.world("foreground 10");
        assert_eq!(deck.poll("foreground"), ["out fg explorer 0 Progman"]);
        // No window in front for a moment, then the same one: nothing new.
        deck.world("foreground 0");
        assert_eq!(deck.poll("foreground"), [] as [&str; 0]);
        deck.world("foreground 10");
        assert_eq!(deck.poll("foreground"), [] as [&str; 0]);
    }

    #[test]
    fn a_process_that_cannot_be_read_is_a_question_mark() {
        let mut deck = with_windows();
        deck.world("foreground 34");
        assert_eq!(deck.poll("foreground"), ["out fg ? 1 Gone"]);
        // A window that is going away belongs to process 0, which .NET calls Idle.
        deck.world("foreground 99");
        assert_eq!(deck.poll("foreground"), ["out fg Idle 0 "]);
    }

    #[test]
    fn a_line_break_in_a_class_name_does_not_break_the_line() {
        let mut deck = with_windows();
        deck.world("foreground 30");
        deck.pc.borrow_mut().windows.get_mut(&30).unwrap().class = "Two\r\nLines".into();
        assert_eq!(deck.poll("foreground"), ["out fg WowClassic 1 Two  Lines"]);
    }
}
