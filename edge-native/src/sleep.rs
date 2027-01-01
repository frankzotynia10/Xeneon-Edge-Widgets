// edge-native sleep --config <path to sleep.json>
// The sleep cover: a full-screen window over the Xeneon Edge with a heavily dimmed wallpaper and a faint clock, like
// edge-helper/sleep.ps1. Turned on and off by a global hotkey, by the lines from the helper, or off by tapping the
// Edge. Started and kept running by edge-helper/sleep-cover.js.
// stdin:  sleep | wake | toggle | reload | quit     (anything else is ignored)
// stdout: state sleeping | state awake | info <text> | error <text>
//
// Two threads:
//   main    the thread that calls run(). It has the window, which also gets the hotkey, and does everything.
//   stdin   hands over the lines, and ends the process when stdin closes, also when the main thread is stuck
//
// While the cover is off there is only a hidden window: no timer, no picture, no GDI+. The picture is made when the
// cover goes on, from the wallpaper of that moment, and is gone with it. While it is on, a timer waits for the next
// full minute, and only a clock that reads differently is drawn.
//
// Unlike the script:
//   - a wallpaper that can't be used is reported when the cover goes on, not at the start and at every "reload"
//   - a damaged EMF picture counts as one that can't be used. The script shows what could be drawn of it
//   - an F-key that there is none of (f0, f25, f1x), which ends the script or makes it take another key, is "not
//     understood", and so is a letter without a key of its own name (é)
//   - a line break in the hotkey's text doesn't make two lines on stdout
//   - a size outside i32 and a "dim" that is no number count as no such screen and as 0; neither can end it
//   - Alt+F4 takes the cover off as Escape does; it leaves the script without a window
//   - a "reload" with a size that no screen has, while the cover is on, leaves the picture as large as the cover
//   - the focus stays where it is when the cover goes on, unless it is at a window that can't be covered otherwise (the
//     taskbar). The script means to leave it too, and takes it where Windows lets it
//   - coordinates are real pixels also where the screens are scaled differently

use std::cell::RefCell;
use std::ffi::{c_void, OsString};
use std::fs;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, BufRead};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, RECT, SYSTEMTIME, WPARAM,
};
use windows::Win32::Globalization::{
    GetDateFormatEx, GetLocaleInfoEx, ENUM_DATE_FORMATS_FLAGS, LOCALE_STIMEFORMAT,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetDC, InvalidateRect, ReleaseDC, ValidateRect, HDC, PAINTSTRUCT,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN, VK_ESCAPE,
};
use windows::Win32::UI::Shell::{FOLDERID_RoamingAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetForegroundWindow, GetMessageW, GetWindow, GetWindowRect, KillTimer, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, GW_HWNDPREV, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDC_ARROW, MSG,
    SET_WINDOW_POS_FLAGS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, WM_APP, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_HOTKEY,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_PAINT, WM_POWERBROADCAST, WM_RBUTTONDOWN,
    WM_SYSKEYDOWN, WM_TIMECHANGE, WM_TIMER, WM_XBUTTONDOWN, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::deck::lines_of;
use crate::failure::Failure;
use crate::mouselock::{Rect, Screens, Size, WindowsScreens};
use crate::picture::{file_words, Art, Clock, Frame};
use crate::text::{lower, upper};
use crate::write_line;

/// How long the main thread gets to end by itself once stdin is closed.
const EXIT_GRACE: Duration = Duration::from_secs(5);
/// The clock is looked at this long after the minute is full: a timer can be a little early.
const AFTER_THE_MINUTE_MS: u32 = 15;
const HOTKEY_ID: i32 = 1;
const TIMER_ID: usize = 1;
const AWAKE: &str = "state awake";
/// There are lines from stdin.
const WM_LINES: u32 = WM_APP;

/// Parses the arguments after `sleep`. Pure: no call to Windows.
pub fn parse_args<I: Iterator<Item = String>>(mut args: I) -> Result<PathBuf, String> {
    match args.next().as_deref() {
        Some("--config") => {}
        Some(other) => return Err(format!("unexpected argument \"{other}\" after sleep")),
        None => return Err("sleep needs --config and the path of sleep.json".into()),
    }
    let config = args
        .next()
        .filter(|path| !path.is_empty())
        .ok_or("--config needs a path")?;
    match args.next() {
        None => Ok(config.into()),
        Some(extra) => Err(format!("unexpected argument \"{extra}\" after sleep")),
    }
}

// ---------- the settings ----------

#[derive(Debug, PartialEq, Clone)]
struct Settings {
    hotkey: String,
    /// Empty: the desktop wallpaper.
    wallpaper: String,
    /// 0 is the wallpaper at full brightness, 1 is black.
    dim: f64,
    clock: bool,
    tap_to_wake: bool,
    /// How the Edge is recognised.
    screen: Size,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "ctrl+alt+shift+f10".into(),
            wallpaper: String::new(),
            dim: 0.88,
            clock: true,
            tap_to_wake: true,
            screen: Size {
                width: 2560,
                height: 720,
            },
        }
    }
}

/// Reads sleep.json the way the script does, which looks for each key with a regular expression: comments, missing
/// commas and the like don't matter, and of a key that is there twice the first one with a value of its kind counts.
/// The error is for a text with a backslash that means nothing: what comes after that key is then left as it is by
/// default, as in the script.
fn read_settings(json: &str) -> (Settings, Option<String>) {
    let mut settings = Settings::default();
    let error = read_into(json, &mut settings).err();
    (settings, error)
}

fn read_into(json: &str, settings: &mut Settings) -> Result<(), String> {
    if let Some(hotkey) = text_of(json, "hotkey") {
        settings.hotkey = unescape(hotkey)?;
    }
    if let Some(wallpaper) = text_of(json, "wallpaper") {
        settings.wallpaper = unescape(wallpaper)?;
    }
    let number = |key, otherwise| number_of(json, key).unwrap_or(otherwise);
    settings.dim = number("dim", settings.dim);
    settings.clock = choice_of(json, "clock").unwrap_or(settings.clock);
    settings.tap_to_wake = choice_of(json, "tapToWake").unwrap_or(settings.tap_to_wake);
    settings.screen = Size {
        width: whole(number("screenWidth", settings.screen.width.into())),
        height: whole(number("screenHeight", settings.screen.height.into())),
    };
    Ok(())
}

/// What C# makes of a number that is to be a whole one: a number too large for it becomes the smallest there is.
fn whole(number: f64) -> i32 {
    let number = number.trunc();
    if number >= f64::from(i32::MIN) && number <= f64::from(i32::MAX) {
        number as i32
    } else {
        i32::MIN
    }
}

/// What `value` finds right after the first `"key" :` where it finds anything.
fn value_of<'a, T>(json: &'a str, key: &str, value: impl Fn(&'a str) -> Option<T>) -> Option<T> {
    let quoted = format!("\"{key}\"");
    json.match_indices(&quoted).find_map(|(at, _)| {
        let rest = json[at + quoted.len()..].trim_start();
        value(rest.strip_prefix(':')?.trim_start())
    })
}

/// A text between quotes, still with its backslashes.
fn text_of<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    value_of(json, key, |rest| {
        let inside = rest.strip_prefix('"')?;
        let mut chars = inside.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '"' => return Some(&inside[..at]),
                // Takes the next character with it, whatever it is, unless the line ends there.
                '\\' if chars.next()?.1 == '\n' => return None,
                _ => {}
            }
        }
        None
    })
}

fn number_of(json: &str, key: &str) -> Option<f64> {
    let found = value_of(json, key, |rest| {
        let digits = rest.strip_prefix('-').unwrap_or(rest);
        let len = digits
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(digits.len());
        (len > 0).then(|| &rest[..rest.len() - digits.len() + len])
    })?;
    found.parse().ok().filter(|number: &f64| number.is_finite())
}

fn choice_of(json: &str, key: &str) -> Option<bool> {
    value_of(json, key, |rest| {
        if rest.starts_with("true") {
            Some(true)
        } else {
            rest.starts_with("false").then_some(false)
        }
    })
}

/// What .NET's Regex.Unescape does, which the script reads a text with: more than JSON's escapes, and a backslash
/// before a letter that means nothing is an error, in .NET's words.
fn unescape(text: &str) -> Result<String, String> {
    let fails = |why: String| Err(format!("parsing \"{text}\" - {why}"));
    let mut out: Vec<u16> = Vec::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
            continue;
        }
        let Some(c) = chars.next() else {
            break; // can't be: text_of takes two at a time
        };
        let unit = match c {
            '0'..='7' => {
                // Up to three octal digits, of which the last 8 bits count.
                let mut code = c as u32 - '0' as u32;
                for _ in 0..2 {
                    let Some(digit) = chars.clone().next().and_then(|c| c.to_digit(8)) else {
                        break;
                    };
                    chars.next();
                    code = code * 8 + digit;
                }
                code as u16 & 0xFF
            }
            'x' | 'u' => {
                let mut code = 0;
                for _ in 0..if c == 'x' { 2 } else { 4 } {
                    let Some(digit) = chars.next().and_then(|c| c.to_digit(16)) else {
                        return fails("Insufficient hexadecimal digits.".into());
                    };
                    code = code << 4 | digit as u16;
                }
                code
            }
            'a' => 0x07,
            'b' => 0x08,
            'e' => 0x1B,
            'f' => 0x0C,
            'n' => 0x0A,
            'r' => 0x0D,
            't' => 0x09,
            'v' => 0x0B,
            'c' => match chars.next() {
                None => return fails("Missing control character.".into()),
                Some(c) => match (c.to_ascii_uppercase() as u32).wrapping_sub('@' as u32) {
                    code @ 0..0x20 => code as u16,
                    _ => return fails("Unrecognized control character.".into()),
                },
            },
            c if c == '_' || c.is_alphanumeric() => {
                return fails(format!("Unrecognized escape sequence \\{c}."));
            }
            c => {
                out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                continue;
            }
        };
        out.push(unit);
    }
    Ok(String::from_utf16_lossy(&out))
}

/// The text of a file, whichever way Windows' programs write it: UTF-8, or UTF-16 with its byte order mark.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|two| unit(*two))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

// ---------- the hotkey ----------

/// A key combination as RegisterHotKey takes it.
#[derive(Debug, PartialEq, Clone, Copy)]
struct Hotkey {
    modifiers: u32,
    vk: u32,
}

/// Reads "ctrl+alt+shift+f10" and the like. None when there is no key in it. What is no key and no modifier is passed
/// over, and of several keys the last one counts, as in the script.
fn parse_hotkey(text: &str) -> Option<Hotkey> {
    const VK_F1: u32 = 0x70;
    let text: String = text.chars().map(lower).collect();
    let mut hotkey = Hotkey {
        modifiers: 0,
        vk: 0,
    };
    for part in text.split('+').map(str::trim) {
        let mut chars = part.chars();
        match (part, chars.next(), chars.next()) {
            ("ctrl" | "control", ..) => hotkey.modifiers |= MOD_CONTROL.0,
            ("alt", ..) => hotkey.modifiers |= MOD_ALT.0,
            ("shift", ..) => hotkey.modifiers |= MOD_SHIFT.0,
            ("win", ..) => hotkey.modifiers |= MOD_WIN.0,
            (_, Some('f'), Some(digit)) if digit.is_ascii_digit() => {
                let number: u32 = part[1..].parse().ok()?;
                hotkey.vk = (1..=24).contains(&number).then(|| VK_F1 + number - 1)?;
            }
            (_, Some(key), None) if key.is_ascii_alphanumeric() => hotkey.vk = upper(key) as u32,
            _ => {}
        }
    }
    hotkey.modifiers |= MOD_NOREPEAT.0;
    (hotkey.vk != 0).then_some(hotkey)
}

// ---------- the clock ----------

/// What the clock reads.
#[derive(Debug, PartialEq, Clone)]
struct Now {
    time: String,
    date: String,
    /// How long until it reads differently.
    next_ms: u32,
}

/// How long until the next full minute, and a moment more.
fn until_next_minute(second: u16, millisecond: u16) -> u32 {
    let gone = u32::from(second.min(59)) * 1000 + u32::from(millisecond.min(999));
    60_000 - gone + AFTER_THE_MINUTE_MS
}

/// How far the clock is from the middle: up to 30 pixels to the sides and 16 up or down, so that nothing sits in one
/// spot all night.
fn nudge(chance: u64) -> (i32, i32) {
    let of = |range: u64, half: u64| (half % (2 * range + 1)) as i32 - range as i32;
    (of(30, chance >> 32), of(16, chance & 0xFFFF_FFFF))
}

/// What stands between the hours and the minutes, from the way the time is written in full ("HH:mm:ss"): .NET puts
/// that where the script has a ":".
fn time_separator(long_time: &str) -> String {
    let mut separator = String::new();
    let mut quoted = false;
    let mut first = None;
    for c in long_time.chars() {
        match c {
            '\'' => quoted = !quoted,
            'H' | 'h' | 'm' | 's' if !quoted => match first {
                // The hours, two digits of them maybe.
                None => first = Some(c),
                Some(part) if part == c && separator.is_empty() => {}
                Some(_) => return separator,
            },
            c if first.is_some() => separator.push(c),
            _ => {}
        }
    }
    String::new()
}

/// The time and the date as the clock has them ("h:mm" and "dddd, MMM d"), in the language of a locale. `locale` is its
/// name; null is the user's own.
fn clock_texts(now: &SYSTEMTIME, locale: PCWSTR) -> (String, String) {
    let text = |room: &[u16], len: i32| {
        // The length counts the 0 at the end, and is 0 when there is no answer.
        let len = usize::try_from(len).unwrap_or(0).saturating_sub(1);
        String::from_utf16_lossy(&room[..len.min(room.len())])
    };
    let mut room = [0u16; 128];
    // SAFETY: a plain call that is told how much room there is.
    let len = unsafe { GetLocaleInfoEx(locale, LOCALE_STIMEFORMAT, Some(&mut room)) };
    let separator = time_separator(&text(&room, len));
    let hour = match now.wHour % 12 {
        0 => 12,
        hour => hour,
    };
    let mut date = |format: PCWSTR| {
        // SAFETY: as above.
        let len = unsafe {
            GetDateFormatEx(
                locale,
                ENUM_DATE_FORMATS_FLAGS(0),
                Some(now),
                format,
                Some(&mut room),
                None,
            )
        };
        text(&room, len)
    };
    // In two parts: next to a day, Windows declines the month's name in some languages, and .NET doesn't.
    let day = [date(w!("dddd, MMM")), date(w!("d"))].join(" ");
    (format!("{hour}{separator}{:02}", now.wMinute), day)
}

// ---------- what the cover does ----------

/// A line from the helper.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Command {
    Sleep,
    Wake,
    Toggle,
    Reload,
    Quit,
}

fn parse_command(line: &str) -> Option<Command> {
    Some(match line.trim() {
        "sleep" => Command::Sleep,
        "wake" => Command::Wake,
        "toggle" => Command::Toggle,
        "reload" => Command::Reload,
        "quit" => Command::Quit,
        _ => return None,
    })
}

/// What the cover asks of the PC. The real one is WindowsPc; the tests have their own.
trait Pc {
    /// Writes a line for the helper.
    fn say(&mut self, line: &str);
    /// What is in sleep.json. None when there is no such file, the error when it can't be read.
    fn config(&mut self) -> Option<Result<String, String>>;
    /// The area of every screen, in the order Windows lists them.
    fn screens(&mut self) -> Vec<Rect>;
    /// Gives up the hotkey there was, and takes another. False when that one can't be had.
    fn take_hotkey(&mut self, hotkey: Option<Hotkey>) -> bool;
    fn now(&mut self) -> Now;
    /// Any number.
    fn chance(&mut self) -> u64;
    /// Makes the picture, this large. The error is for a wallpaper that can't be used, which leaves the gradient.
    fn make_picture(&mut self, size: Size, wallpaper: &str, dim: f64) -> Result<(), String>;
    /// Shows the cover there, with the picture, in front of everything and without taking the focus.
    fn show(&mut self, area: Rect, clock: Option<&Clock>);
    /// Moves the cover there, as it is.
    fn place(&mut self, area: Rect);
    /// Has the cover drawn again.
    fn repaint(&mut self);
    /// Takes the cover away, and frees all that it needed.
    fn hide(&mut self);
    /// Has `Cover::look` called in so many ms, or not at all.
    fn look_in(&mut self, ms: Option<u32>);
}

/// All that there is to the cover.
struct Cover {
    settings: Settings,
    /// How large the picture is, while the cover is on.
    on: Option<Size>,
    offset: (i32, i32),
    /// What the clock on the cover reads. None without a clock, and while the cover is off.
    clock: Option<Clock>,
}

fn size_of(area: Rect) -> Size {
    Size {
        width: area.right.saturating_sub(area.left),
        height: area.bottom.saturating_sub(area.top),
    }
}

impl Cover {
    /// Reads the settings and takes the hotkey. The cover is off.
    fn start(pc: &mut impl Pc) -> Self {
        let mut cover = Self {
            settings: Settings::default(),
            on: None,
            offset: (0, 0),
            clock: None,
        };
        cover.read_settings(pc);
        pc.say(AWAKE);
        cover
    }

    fn read_settings(&mut self, pc: &mut impl Pc) {
        let (settings, error) = match pc.config() {
            None => (Settings::default(), None),
            Some(Ok(json)) => read_settings(&json),
            Some(Err(why)) => (Settings::default(), Some(why)),
        };
        if let Some(why) = error {
            pc.say(&one_line(&format!("error settings: {why}")));
        }
        self.settings = settings;

        let text = &self.settings.hotkey;
        let line = if text.trim().is_empty() {
            pc.take_hotkey(None);
            "info hotkey off".into()
        } else if let Some(hotkey) = parse_hotkey(text) {
            if pc.take_hotkey(Some(hotkey)) {
                format!("info hotkey {text}")
            } else {
                format!("error hotkey {text} is already taken by another app")
            }
        } else {
            pc.take_hotkey(None);
            format!("error hotkey '{text}' not understood")
        };
        pc.say(&one_line(&line));
    }

    /// The Edge: the first screen of exactly the size in the settings.
    fn edge(&self, pc: &mut impl Pc) -> Option<Rect> {
        pc.screens()
            .into_iter()
            .find(|area| area.is_sized(self.settings.screen))
    }

    fn make_picture(&mut self, pc: &mut impl Pc, size: Size) {
        let Settings { wallpaper, dim, .. } = &self.settings;
        if let Err(why) = pc.make_picture(size, wallpaper, *dim) {
            pc.say(&one_line(&format!("error wallpaper: {why}")));
        }
        self.on = Some(size);
    }

    /// Sets the clock and the timer for the next look at it. No clock, no timer.
    fn set_clock(&mut self, pc: &mut impl Pc) {
        if !self.settings.clock {
            self.clock = None;
            pc.look_in(None);
            return;
        }
        let Now {
            time,
            date,
            next_ms,
        } = pc.now();
        let offset = self.offset;
        self.clock = Some(Clock { time, date, offset });
        pc.look_in(Some(next_ms));
    }

    /// Does what a line from the helper asks. False for the one that ends it all.
    fn obey(&mut self, pc: &mut impl Pc, command: Command) -> bool {
        match command {
            Command::Sleep => self.sleep(pc),
            Command::Wake => self.wake(pc),
            Command::Toggle => self.toggle(pc),
            Command::Reload => self.reload(pc),
            Command::Quit => return false,
        }
        true
    }

    fn sleep(&mut self, pc: &mut impl Pc) {
        if self.on.is_some() {
            return;
        }
        let Some(area) = self.edge(pc) else {
            let Size { width, height } = self.settings.screen;
            pc.say(&format!(
                "error Edge screen not found (looking for {width}x{height})"
            ));
            return;
        };
        self.make_picture(pc, size_of(area));
        self.offset = nudge(pc.chance());
        self.set_clock(pc);
        pc.show(area, self.clock.as_ref());
        pc.say("state sleeping");
    }

    fn wake(&mut self, pc: &mut impl Pc) {
        if self.on.take().is_none() {
            return;
        }
        self.clock = None;
        pc.look_in(None);
        pc.hide();
        pc.say(AWAKE);
    }

    fn toggle(&mut self, pc: &mut impl Pc) {
        if self.on.is_some() {
            self.wake(pc);
        } else {
            self.sleep(pc);
        }
    }

    fn reload(&mut self, pc: &mut impl Pc) {
        self.read_settings(pc);
        if let Some(size) = self.on {
            let edge = self.edge(pc);
            self.make_picture(pc, edge.map_or(size, size_of));
            self.place(pc, edge);
            self.set_clock(pc);
            pc.repaint();
        }
        pc.say("info reloaded");
    }

    /// Puts the cover where the Edge is now. Without one it stays.
    fn place(&mut self, pc: &mut impl Pc, edge: Option<Rect>) {
        match edge {
            Some(area) => {
                if self.on != Some(size_of(area)) {
                    self.make_picture(pc, size_of(area));
                }
                pc.place(area);
            }
            None => pc.say("error Edge screen not found"),
        }
    }

    /// The screens changed.
    fn screens_changed(&mut self, pc: &mut impl Pc) {
        if self.on.is_some() {
            let edge = self.edge(pc);
            self.place(pc, edge);
            pc.repaint();
        }
    }

    /// Looks at the clock: at the full minute, and when somebody set it or the PC was asleep.
    fn look(&mut self, pc: &mut impl Pc) {
        let Some(clock) = &mut self.clock else { return };
        let Now {
            time,
            date,
            next_ms,
        } = pc.now();
        if clock.time != time || clock.date != date {
            self.offset = nudge(pc.chance());
            let offset = self.offset;
            *clock = Clock { time, date, offset };
            pc.repaint();
        }
        pc.look_in(Some(next_ms));
    }

    fn tapped(&mut self, pc: &mut impl Pc) {
        if self.settings.tap_to_wake {
            self.wake(pc);
        }
    }
}

/// A text of somebody else's as part of one line on stdout.
fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

// ---------- Windows ----------

/// %APPDATA%, where Windows keeps its own copy of the wallpaper.
fn app_data() -> Option<PathBuf> {
    // SAFETY: the text is Windows', and is freed once it is copied.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_RoamingAppData, KF_FLAG_DEFAULT, None).ok()?;
        let copy = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.as_ptr() as *const c_void));
        Some(copy.into())
    }
}

/// The user's wallpaper, or None when there is none (a plain colour).
fn desktop_wallpaper() -> Option<PathBuf> {
    let mut path = vec![0u16; 1024];
    let mut bytes = (path.len() * 2) as u32;
    // SAFETY: a plain call that is told how much room there is. The text it gives ends with a 0.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\Desktop"),
            w!("WallPaper"),
            RRF_RT_REG_SZ,
            None,
            Some(path.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if read == ERROR_SUCCESS {
        path.truncate(path.iter().position(|unit| *unit == 0).unwrap_or(0));
        let path = PathBuf::from(OsString::from_wide(&path));
        if path.is_file() {
            return Some(path);
        }
    }
    let path = app_data()?.join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    path.is_file().then_some(path)
}

struct WindowsPc {
    window: HWND,
    config: PathBuf,
    art: Option<Art>,
}

impl WindowsPc {
    /// How large the window is inside, which for this one is all of it.
    fn size(&self) -> Size {
        let mut area = RECT::default();
        // SAFETY: the RECT is ours to be written to. It stays 0 x 0 when Windows won't tell.
        let _ = unsafe { GetClientRect(self.window, &mut area) };
        Size {
            width: area.right,
            height: area.bottom,
        }
    }

    fn move_window(&self, after: Option<HWND>, area: Rect, flags: SET_WINDOW_POS_FLAGS) {
        let Size { width, height } = size_of(area);
        // SAFETY: a plain call. A move that Windows refuses leaves the window where it is.
        let _ = unsafe {
            SetWindowPos(
                self.window,
                after,
                area.left,
                area.top,
                width,
                height,
                flags | SWP_NOACTIVATE,
            )
        };
    }

    /// Whether the window with the focus is still in front of the cover. The taskbar is, when it has the focus: nothing
    /// gets in front of it then without taking the focus.
    fn focus_is_in_front(&self, area: Rect) -> bool {
        // SAFETY: plain calls, which are fine with a window that is gone; the RECT is ours to be written to.
        unsafe {
            let focused = GetForegroundWindow();
            let mut place = RECT::default();
            if focused.is_invalid() || GetWindowRect(focused, &mut place).is_err() {
                return false;
            }
            let apart = place.right <= area.left
                || place.left >= area.right
                || place.bottom <= area.top
                || place.top >= area.bottom;
            if apart {
                return false;
            }
            // The windows in front of the cover, one by one. There is an end to it, should their order change meanwhile.
            let mut window = self.window;
            for _ in 0..1000 {
                match GetWindow(window, GW_HWNDPREV) {
                    Ok(next) if next == focused => return true,
                    Ok(next) => window = next,
                    Err(_) => break,
                }
            }
            false
        }
    }

    fn paint(&self, screen: HDC, clock: Option<&Clock>) {
        let Size { width, height } = self.size();
        if width > 0 && height > 0 {
            if let Some(frame) = Frame::new(self.art.as_ref(), width, height, clock) {
                frame.copy_to(screen);
            }
        }
    }
}

impl Pc for WindowsPc {
    fn say(&mut self, line: &str) {
        write_line(io::stdout(), line);
    }

    fn config(&mut self) -> Option<Result<String, String>> {
        if !self.config.is_file() {
            return None;
        }
        let read = fs::read(&self.config);
        Some(match read {
            Ok(bytes) => Ok(decode(&bytes)),
            Err(error) => Err(file_words(&self.config, &error)),
        })
    }

    fn screens(&mut self) -> Vec<Rect> {
        let screens = WindowsScreens;
        screens
            .all()
            .into_iter()
            .filter_map(|screen| screens.area(screen))
            .collect()
    }

    fn take_hotkey(&mut self, hotkey: Option<Hotkey>) -> bool {
        // SAFETY: plain calls. There is nothing to give up the first time, which Windows then says.
        unsafe {
            let _ = UnregisterHotKey(Some(self.window), HOTKEY_ID);
            hotkey.is_some_and(|Hotkey { modifiers, vk }| {
                let modifiers = HOT_KEY_MODIFIERS(modifiers);
                RegisterHotKey(Some(self.window), HOTKEY_ID, modifiers, vk).is_ok()
            })
        }
    }

    fn now(&mut self) -> Now {
        // SAFETY: a plain call.
        let now = unsafe { GetLocalTime() };
        let (time, date) = clock_texts(&now, PCWSTR::null());
        Now {
            time,
            date,
            next_ms: until_next_minute(now.wSecond, now.wMilliseconds),
        }
    }

    fn chance(&mut self) -> u64 {
        // The standard library's hash maps start from random numbers; this is one of them.
        RandomState::new().hash_one(())
    }

    fn make_picture(&mut self, size: Size, wallpaper: &str, dim: f64) -> Result<(), String> {
        // The old one first: there is no need to have both in memory.
        self.art = None;
        let path = if wallpaper.is_empty() {
            desktop_wallpaper()
        } else {
            Some(PathBuf::from(wallpaper)).filter(|path| path.is_file())
        };
        let mut error = None;
        self.art = Art::new(
            size.width,
            size.height,
            path.as_deref().map(Path::new),
            dim,
            |why| error = Some(why),
        );
        error.map_or(Ok(()), Err)
    }

    fn show(&mut self, area: Rect, clock: Option<&Clock>) {
        let Size { width, height } = size_of(area);
        // Drawn before the window is there, so that it doesn't show up black first.
        let frame = Frame::new(self.art.as_ref(), width, height, clock);
        // To the front of the windows that stay on top: it is only put there when it comes from the others. Even then
        // Windows leaves the one with the focus in front of it, which can be a dashboard on the Edge that was just
        // touched, so it is put on top once more.
        self.move_window(Some(HWND_NOTOPMOST), area, SWP_NOMOVE | SWP_NOSIZE);
        self.move_window(Some(HWND_TOPMOST), area, SWP_SHOWWINDOW);
        self.move_window(Some(HWND_TOP), area, SWP_NOMOVE | SWP_NOSIZE);
        if let Some(frame) = frame {
            // SAFETY: plain calls; the DC is given back.
            unsafe {
                let screen = GetDC(Some(self.window));
                if !screen.is_invalid() {
                    frame.copy_to(screen);
                    ReleaseDC(Some(self.window), screen);
                    let _ = ValidateRect(Some(self.window), None);
                }
            }
        }
        if self.focus_is_in_front(area) {
            // SAFETY: a plain call. Windows can refuse it.
            let _ = unsafe { SetForegroundWindow(self.window) };
        }
    }

    fn place(&mut self, area: Rect) {
        self.move_window(None, area, SWP_NOZORDER);
    }

    fn repaint(&mut self) {
        // SAFETY: a plain call. WM_PAINT follows when there is nothing else to do.
        let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    fn hide(&mut self) {
        // SAFETY: a plain call. It tells whether the window was there to be seen.
        let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        self.art = None;
    }

    fn look_in(&mut self, ms: Option<u32>) {
        // SAFETY: plain calls. A timer with the same number takes the place of the one before.
        unsafe {
            match ms {
                Some(ms) => {
                    SetTimer(Some(self.window), TIMER_ID, ms, None);
                }
                None => {
                    let _ = KillTimer(Some(self.window), TIMER_ID);
                }
            }
        }
    }
}

// ---------- running it ----------

struct App {
    cover: Cover,
    pc: WindowsPc,
    commands: Receiver<Command>,
}

impl App {
    fn commands(&mut self) {
        let Self {
            cover,
            pc,
            commands,
        } = self;
        for command in commands.try_iter() {
            if !cover.obey(pc, command) {
                // SAFETY: a plain call. It ends the loop in run().
                unsafe { PostQuitMessage(0) };
                return;
            }
        }
    }
}

thread_local! {
    /// The main thread's.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Does something with the App. False when it is in the middle of something else: some calls to Windows come back to
/// the window before they return. A RefCell that is taken twice would be a panic, which would end the process.
fn with_app(what: impl FnOnce(&mut App)) -> bool {
    APP.try_with(|app| match app.try_borrow_mut() {
        Ok(mut app) => {
            if let Some(app) = app.as_mut() {
                what(app);
            }
            true
        }
        Err(_) => false,
    })
    .unwrap_or(true)
}

/// Windows calls this for everything that happens to the window.
unsafe extern "system" fn window_event(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let handled = |what: fn(&mut App)| {
        if !with_app(what) {
            // SAFETY: a plain call. It comes again once the App is free.
            let _ = unsafe { PostMessageW(Some(window), message, wparam, lparam) };
        }
    };
    match message {
        WM_LINES => handled(App::commands),
        WM_HOTKEY if wparam.0 == HOTKEY_ID as usize => handled(|app| app.cover.toggle(&mut app.pc)),
        WM_TIMER => handled(|app| app.cover.look(&mut app.pc)),
        // The clock was set, or the PC is back from sleep.
        WM_TIMECHANGE | WM_POWERBROADCAST => {
            handled(|app| app.cover.look(&mut app.pc));
            return LRESULT(1);
        }
        WM_DISPLAYCHANGE => handled(|app| app.cover.screens_changed(&mut app.pc)),
        // A tap is one of these too: Windows makes a click of it for a window that doesn't ask for touch.
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
            handled(|app| app.cover.tapped(&mut app.pc));
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if wparam.0 == usize::from(VK_ESCAPE.0) => {
            handled(|app| app.cover.wake(&mut app.pc));
        }
        // Alt+F4. The window itself stays: the hotkey needs it.
        WM_CLOSE => handled(|app| app.cover.wake(&mut app.pc)),
        WM_PAINT => {
            // One that comes while the App is busy is left: as long as the window is not drawn, there is another.
            with_app(|app| {
                let mut painting = PAINTSTRUCT::default();
                // SAFETY: plain calls for the window that this message is for.
                unsafe {
                    let screen = BeginPaint(window, &mut painting);
                    if app.cover.on.is_some() && !screen.is_invalid() {
                        app.pc.paint(screen, app.cover.clock.as_ref());
                    }
                    let _ = EndPaint(window, &painting);
                }
            });
        }
        // All of it is drawn by WM_PAINT: blank in between would be a flicker.
        WM_ERASEBKGND => return LRESULT(1),
        // The size is the screen's, however it is scaled.
        WM_DPICHANGED => {}
        // SAFETY: the message is passed on just as it came.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// Hands every command from stdin to the main thread, and posts a message for it. When stdin closes the process ends,
/// also when the main thread is stuck in a call to Windows.
fn read_lines(to_main: Sender<Command>, window: isize) {
    let send = |command| {
        let sent = to_main.send(command).is_ok();
        // SAFETY: a plain call. A window that is gone is refused.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(window as *mut c_void)),
                WM_LINES,
                WPARAM(0),
                LPARAM(0),
            )
        };
        sent
    };
    let mut stdin = io::stdin().lock();
    let mut read = Vec::new();
    let mut first = true;
    loop {
        read.clear();
        match stdin.read_until(b'\n', &mut read) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                // A byte order mark can come before the first line.
                let text = match read.strip_prefix(b"\xEF\xBB\xBF") {
                    Some(rest) if first => rest,
                    _ => &read,
                };
                first = false;
                for command in lines_of(text).iter().filter_map(|line| parse_command(line)) {
                    if !send(command) {
                        return;
                    }
                }
            }
        }
    }
    send(Command::Quit);
    thread::sleep(EXIT_GRACE);
    std::process::exit(0);
}

/// Makes the cover's window, hidden.
fn make_window() -> Result<HWND, Failure> {
    let class_name = w!("EdgeNativeSleepCover");
    // SAFETY: plain calls. The function that is called back is there for as long as the process is.
    unsafe {
        let module = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_event),
            hInstance: module,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        // A tool window has no taskbar button and is not in Alt+Tab.
        Ok(CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module),
            None,
        )?)
    }
}

/// Runs the cover until stdin closes or says so.
pub fn run(config: PathBuf) -> ExitCode {
    let failed = |why: &str| {
        write_line(io::stderr(), &format!("edge-native: sleep {why}"));
        ExitCode::from(1)
    };
    // Real pixels, before the first coordinate is read. Older Windows does not have it, and goes without.
    // SAFETY: a plain call.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let window = match make_window() {
        Ok(window) => window,
        Err(Failure(why)) => return failed(&format!("could not start: no window: {why}")),
    };
    let mut pc = WindowsPc {
        window,
        config,
        art: None,
    };
    let cover = Cover::start(&mut pc);
    let (to_main, commands) = mpsc::channel();
    APP.set(Some(App {
        cover,
        pc,
        commands,
    }));
    let number = window.0 as isize;
    let reader = thread::Builder::new().name("stdin".into());
    if let Err(error) = reader.spawn(move || read_lines(to_main, number)) {
        return failed(&format!("could not start: {error}"));
    }

    let mut message = MSG::default();
    let ended = loop {
        // SAFETY: plain calls; the MSG is ours to be written to.
        match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
            0 => break ExitCode::SUCCESS,
            -1 => break failed("stopped: Windows' message loop failed"),
            // SAFETY: as above.
            _ => unsafe {
                DispatchMessageW(&message);
            },
        }
    };
    // Here, and not while the process ends: GDI+ waits for its own thread, which is gone by then.
    drop(APP.take());
    // SAFETY: a plain call for this thread's own window.
    let _ = unsafe { DestroyWindow(window) };
    ended
}

// ---------- tests ----------
// No test makes a window, takes a key or looks at a screen: the PC is made up. testdata/sleep-golden.txt is what the
// script itself read, said and did on the same made-up PC: tools/sleep-golden.ps1 runs the script's own code to write it.

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::HashMap;

    const GOLDEN: &str = include_str!("../testdata/sleep-golden.txt");

    /// A field of the golden file as the text it stands for.
    fn field(text: &str) -> String {
        let mut units = Vec::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            let unit = match c {
                '\\' => match chars.next() {
                    Some('u') => {
                        let (code, rest) = chars.as_str().split_at(4);
                        chars = rest.chars();
                        u16::from_str_radix(code, 16).unwrap()
                    }
                    c => c.unwrap() as u16,
                },
                c => c as u16,
            };
            units.push(unit);
        }
        String::from_utf16(&units).unwrap()
    }

    /// The golden file's lines of one kind, each in its parts after the first.
    pub fn golden(kind: &str) -> impl Iterator<Item = Vec<String>> + '_ {
        GOLDEN
            .lines()
            .filter_map(move |line| line.strip_prefix(kind)?.strip_prefix('\t'))
            .map(|line| line.split('\t').map(field).collect())
    }

    // ---------- the script's own answers ----------

    #[test]
    fn every_golden_file_is_read_as_the_script_reads_it() {
        let (mut read, mut errors) = (0, 0);
        for part in golden("settings") {
            let [how, json, hotkey, wallpaper, dim, clock, tap, width, height, said] = &part[..]
            else {
                panic!("{part:?}");
            };
            let with_mark = format!("\u{feff}{json}");
            let bytes: Vec<u8> = match how.as_str() {
                "utf-8" => json.as_bytes().into(),
                "utf-8-bom" => with_mark.as_bytes().into(),
                "utf-16le" => with_mark
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
                "utf-16be" => with_mark
                    .encode_utf16()
                    .flat_map(u16::to_be_bytes)
                    .collect(),
                other => panic!("{other}"),
            };
            let expected = Settings {
                hotkey: hotkey.clone(),
                wallpaper: wallpaper.clone(),
                dim: dim.parse().unwrap(),
                clock: clock == "True",
                tap_to_wake: tap == "True",
                screen: Size {
                    width: width.parse().unwrap(),
                    height: height.parse().unwrap(),
                },
            };
            let (settings, error) = read_settings(&decode(&bytes));
            assert_eq!(settings, expected, "{how} {json}");
            let error = error.map_or("-".into(), |why| format!("error settings: {why}"));
            assert_eq!(&error, said, "{how} {json}");
            read += 1;
            errors += usize::from(said != "-");
        }
        assert!(read >= 90 && errors >= 12, "{read} {errors}");
    }

    /// Where the script ends on a text, or takes a key that nobody asked for.
    const NOT_AS_THE_SCRIPT: [&str; 11] = [
        "f0",
        "f25",
        "f99",
        "f144",
        "f145",
        "f1x",
        "f1 2",
        "f9999999999",
        "ctrl+é",
        "я",
        "ctrl+ß",
    ];

    #[test]
    fn every_golden_hotkey_is_the_key_the_script_takes() {
        let (mut keys, mut none, mut other) = (0, 0, 0);
        for part in golden("hotkey") {
            let [text, takes, said] = &part[..] else {
                panic!("{part:?}");
            };
            let mut pc = Fake::new(&format!("{{\"hotkey\":\"{text}\"}}"), &[]);
            Cover::start(&mut pc);
            let ours = parse_hotkey(text);
            if NOT_AS_THE_SCRIPT.contains(&text.as_str()) {
                assert_eq!(ours, None, "{text:?}");
                let line = format!("out error hotkey '{text}' not understood");
                assert_eq!(pc.did, ["drop", &line, "out state awake"]);
                other += 1;
                continue;
            }
            let ours = ours.map_or("-".into(), |key| format!("{} {}", key.modifiers, key.vk));
            assert_eq!(&ours, takes, "{text:?}");
            assert_eq!(pc.did[pc.did.len() - 2], format!("out {said}"), "{text:?}");
            keys += usize::from(takes != "-");
            none += usize::from(takes == "-");
        }
        assert_eq!(other, NOT_AS_THE_SCRIPT.len());
        assert!(keys >= 28 && none >= 15, "{keys} {none}");
    }

    fn system_time(text: &str) -> SYSTEMTIME {
        let numbers: Vec<u16> = text
            .split(['-', ' ', ':'])
            .map(|number| number.parse().unwrap())
            .collect();
        SYSTEMTIME {
            wYear: numbers[0],
            wMonth: numbers[1],
            wDay: numbers[2],
            wHour: numbers[3],
            wMinute: numbers[4],
            ..Default::default()
        }
    }

    /// The clock at a time like "2026-03-14 15:09", in English.
    pub fn english(time: &str) -> (String, String) {
        clock_texts(&system_time(time), w!("en-US"))
    }

    #[test]
    fn the_clock_reads_what_the_scripts_does() {
        let mut times = 0;
        for part in golden("time") {
            let (time, date) = english(&part[0]);
            assert_eq!([time, date], part[1..], "{}", part[0]);
            times += 1;
        }
        assert!(times >= 12);
    }

    #[test]
    fn the_clock_moves_as_far_as_the_scripts_does() {
        let ranges: Vec<(i32, i32)> = golden("nudge")
            .map(|part| (part[0].parse().unwrap(), part[1].parse().unwrap()))
            .collect();
        let places: Vec<(i32, i32)> = (0..61u64 * 33)
            .map(|n| nudge(n << 32 | n))
            .chain([
                nudge(0),
                nudge(u64::MAX),
                nudge(1 << 63),
                nudge(u64::MAX >> 32),
            ])
            .collect();
        for (at, (from, to)) in ranges.iter().enumerate() {
            let moves = || places.iter().map(|place| [place.0, place.1][at]);
            // `to` is one too far, as Random.Next has it.
            assert_eq!((moves().min(), moves().max()), (Some(*from), Some(to - 1)));
            assert!((*from..*to).all(|place| moves().any(|other| other == place)));
        }
        assert_eq!(ranges.len(), 2);
    }

    /// A made-up PC.
    struct Fake {
        /// What was said and done, as in the golden file.
        did: Vec<String>,
        config: Option<Result<String, String>>,
        screens: Vec<Rect>,
        taken: bool,
        now: Now,
        chance: u64,
        bad_wallpaper: Option<&'static str>,
        /// Every picture that was made, and the one there is.
        pictures: Vec<(Size, String, f64)>,
        picture: Option<Size>,
        /// What is on the screen: where, and the clock. None while there is no cover.
        shown: Option<(Rect, Option<Clock>)>,
        repaints: usize,
        timer: Option<u32>,
    }

    impl Fake {
        fn new(config: &str, screens: &[Rect]) -> Self {
            Self {
                did: Vec::new(),
                config: Some(Ok(config.into())),
                screens: screens.into(),
                taken: false,
                now: now("3:09", "Saturday, Mar 14", 34_015),
                chance: 0,
                bad_wallpaper: None,
                pictures: Vec::new(),
                picture: None,
                shown: None,
                repaints: 0,
                timer: None,
            }
        }

        /// What was said since the last time.
        fn said(&mut self) -> Vec<String> {
            self.did
                .drain(..)
                .filter_map(|did| Some(did.strip_prefix("out ")?.to_string()))
                .collect()
        }
    }

    fn now(time: &str, date: &str, next_ms: u32) -> Now {
        Now {
            time: time.into(),
            date: date.into(),
            next_ms,
        }
    }

    impl Pc for Fake {
        fn say(&mut self, line: &str) {
            self.did.push(format!("out {line}"));
        }
        fn config(&mut self) -> Option<Result<String, String>> {
            self.config.clone()
        }
        fn screens(&mut self) -> Vec<Rect> {
            self.screens.clone()
        }
        fn take_hotkey(&mut self, hotkey: Option<Hotkey>) -> bool {
            self.did.push("drop".into());
            let Some(Hotkey { modifiers, vk }) = hotkey else {
                return false;
            };
            self.did.push(format!("take {modifiers} {vk}"));
            !self.taken
        }
        fn now(&mut self) -> Now {
            self.now.clone()
        }
        fn chance(&mut self) -> u64 {
            self.chance
        }
        fn make_picture(&mut self, size: Size, wallpaper: &str, dim: f64) -> Result<(), String> {
            self.pictures.push((size, wallpaper.into(), dim));
            self.picture = Some(size);
            self.bad_wallpaper.map_or(Ok(()), |why| Err(why.into()))
        }
        fn show(&mut self, area: Rect, clock: Option<&Clock>) {
            assert_eq!(
                self.picture,
                Some(size_of(area)),
                "shown without its picture"
            );
            self.did.push(at(area));
            self.did.push("show".into());
            self.shown = Some((area, clock.cloned()));
        }
        fn place(&mut self, area: Rect) {
            assert_eq!(
                self.picture,
                Some(size_of(area)),
                "another size than its picture"
            );
            self.did.push(at(area));
            self.shown.as_mut().unwrap().0 = area;
        }
        fn repaint(&mut self) {
            assert!(self.shown.is_some());
            self.repaints += 1;
        }
        fn hide(&mut self) {
            self.did.push("hide".into());
            self.shown = None;
            self.picture = None;
        }
        fn look_in(&mut self, ms: Option<u32>) {
            self.timer = ms;
        }
    }

    fn at(area: Rect) -> String {
        format!(
            "at {},{},{},{}",
            area.left, area.top, area.right, area.bottom
        )
    }

    fn area(text: &str) -> Rect {
        let sides: Vec<i32> = text.split(',').map(|side| side.parse().unwrap()).collect();
        let [left, top, right, bottom] = sides[..] else {
            panic!("{text}");
        };
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    fn running(cover: &mut Option<Cover>) -> &mut Cover {
        cover.as_mut().expect("the script has started")
    }

    #[test]
    fn the_cover_says_and_does_what_the_script_does_in_every_golden_session() {
        let mut lines = GOLDEN
            .lines()
            .skip_while(|line| !line.starts_with("session\t"))
            .map(|line| line.split('\t').map(field).collect::<Vec<String>>())
            .peekable();
        let mut pc = Fake::new("", &[]);
        let mut cover = None;
        let mut name = String::new();
        let mut kinds: HashMap<String, usize> = HashMap::new();
        while let Some(step) = lines.next() {
            let word = |at: usize| step[at].as_str();
            match word(0) {
                "session" => {
                    name = step[1].clone();
                    pc = Fake::new("", &[]);
                    cover = None;
                }
                "config" => pc.config = step.get(1).cloned().map(Ok),
                "screens" => pc.screens = step[1..].iter().map(|text| area(text)).collect(),
                "taken" => pc.taken = word(1) == "yes",
                "start" => cover = Some(Cover::start(&mut pc)),
                "line" => {
                    if let Some(command) = parse_command(word(1)) {
                        let goes_on = running(&mut cover).obey(&mut pc, command);
                        assert_eq!(goes_on, word(1).trim() != "quit");
                    }
                }
                "hotkey" => running(&mut cover).toggle(&mut pc),
                "mouse" => running(&mut cover).tapped(&mut pc),
                "key" if word(1) == "27" => running(&mut cover).wake(&mut pc),
                "key" => {}
                "display" => running(&mut cover).screens_changed(&mut pc),
                other => panic!("no such step: {other}"),
            }
            *kinds.entry(step[0].clone()).or_default() += 1;
            let mut theirs = Vec::new();
            while let Some(did) = lines.next_if(|line| {
                ["out", "drop", "take", "at", "show", "hide"]
                    .iter()
                    .any(|effect| line[0].split(' ').next() == Some(effect))
            }) {
                theirs.push(did.join("\t"));
            }
            assert_eq!(pc.did, theirs, "{name}: {step:?}");
            pc.did.clear();
            // Nothing is left behind while the cover is off.
            if pc.shown.is_none() {
                assert_eq!((pc.picture, pc.timer), (None, None), "{name}: {step:?}");
            }
        }
        for (kind, times) in [
            ("session", 17),
            ("line", 60),
            ("hotkey", 9),
            ("mouse", 10),
            ("key", 6),
            ("display", 9),
        ] {
            assert!(kinds[kind] >= times, "{kinds:?}");
        }
    }

    // ---------- the cover ----------

    const EDGE: &str = "800,0,3360,720";

    /// The cover on a PC with a main screen and the Edge.
    fn cover(config: &str) -> (Fake, Cover) {
        let mut pc = Fake::new(config, &[area("0,0,800,600"), area(EDGE)]);
        let cover = Cover::start(&mut pc);
        pc.did.clear();
        (pc, cover)
    }

    fn clock_shown(pc: &Fake, cover: &Cover) -> Clock {
        let shown = pc.shown.as_ref().unwrap();
        assert!(shown.1.is_some());
        cover.clock.clone().unwrap()
    }

    #[test]
    fn nothing_is_made_before_the_cover_goes_on_and_nothing_is_left_after() {
        let (mut pc, mut cover) = cover(r#"{"wallpaper":"C:\\night.jpg","dim":0.5}"#);
        cover.look(&mut pc);
        cover.reload(&mut pc);
        cover.screens_changed(&mut pc);
        assert!(pc.pictures.is_empty());
        assert_eq!((pc.timer, pc.repaints), (None, 0));
        let size = Size {
            width: 2560,
            height: 720,
        };
        for times in 1..=3 {
            cover.sleep(&mut pc);
            assert_eq!(pc.pictures.len(), times);
            assert_eq!(pc.pictures[0], (size, "C:\\night.jpg".into(), 0.5));
            assert_eq!(pc.timer, Some(34_015));
            cover.sleep(&mut pc);
            cover.wake(&mut pc);
            cover.wake(&mut pc);
            assert_eq!(
                (pc.picture, pc.timer, cover.clock.is_some()),
                (None, None, false)
            );
        }
        // It was drawn when it was shown, and never again.
        assert_eq!(pc.repaints, 0);
    }

    #[test]
    fn a_wallpaper_that_cant_be_used_is_said_before_the_state_and_the_cover_goes_on() {
        let (mut pc, mut cover) = cover("{}");
        pc.bad_wallpaper = Some("Parameter is\r\nnot valid.");
        cover.sleep(&mut pc);
        let error = "error wallpaper: Parameter is  not valid.";
        assert_eq!(pc.said(), [error, "state sleeping"]);
        cover.reload(&mut pc);
        assert_eq!(
            pc.said(),
            ["info hotkey ctrl+alt+shift+f10", error, "info reloaded"]
        );
    }

    #[test]
    fn a_settings_file_that_cant_be_read_is_said_and_the_defaults_count() {
        let (mut pc, mut cover) = cover(r#"{"hotkey":"","dim":0.5}"#);
        pc.config = Some(Err("it is locked".into()));
        cover.reload(&mut pc);
        assert_eq!(
            pc.said(),
            [
                "error settings: it is locked",
                "info hotkey ctrl+alt+shift+f10",
                "info reloaded"
            ]
        );
        assert_eq!(cover.settings, Settings::default());
    }

    #[test]
    fn the_clock_is_drawn_again_only_when_it_reads_differently() {
        let (mut pc, mut cover) = cover("{}");
        pc.chance = 0;
        cover.sleep(&mut pc);
        let first = clock_shown(&pc, &cover);
        assert_eq!((first.time.as_str(), first.offset), ("3:09", (-30, -16)));
        // A little early: nothing but another wait.
        pc.chance = 7 << 32 | 8;
        pc.now.next_ms = 18;
        cover.look(&mut pc);
        assert_eq!((pc.repaints, pc.timer), (0, Some(18)));
        assert_eq!(cover.clock, Some(first));
        // The minute.
        pc.now = now("3:10", "Saturday, Mar 14", 60_000);
        cover.look(&mut pc);
        assert_eq!((pc.repaints, pc.timer), (1, Some(60_000)));
        let second = cover.clock.clone().unwrap();
        assert_eq!((second.time.as_str(), second.offset), ("3:10", (-23, -8)));
        cover.look(&mut pc);
        assert_eq!(pc.repaints, 1);
        // Another day at the same time, as after the date was set.
        pc.now = now("3:10", "Sunday, Mar 15", 5_000);
        cover.look(&mut pc);
        assert_eq!((pc.repaints, pc.timer), (2, Some(5_000)));
        assert_eq!(cover.clock.as_ref().unwrap().date, "Sunday, Mar 15");
        // A "reload" leaves it where it is.
        pc.chance = 0;
        cover.reload(&mut pc);
        assert_eq!(cover.clock.as_ref().unwrap().offset, (-23, -8));
        assert_eq!(pc.repaints, 3);
    }

    #[test]
    fn without_a_clock_there_is_no_timer() {
        let (mut pc, mut cover) = cover(r#"{"clock":false}"#);
        cover.sleep(&mut pc);
        assert_eq!(pc.shown, Some((area(EDGE), None)));
        assert_eq!((pc.timer, cover.clock.is_some()), (None, false));
        pc.now = now("3:10", "Saturday, Mar 14", 60_000);
        cover.look(&mut pc);
        assert_eq!((pc.timer, pc.repaints), (None, 0));
        // It comes and goes with a "reload".
        for (config, timer) in [
            (r#"{"clock":true}"#, Some(60_000)),
            (r#"{"clock":false}"#, None),
        ] {
            pc.config = Some(Ok(config.into()));
            cover.reload(&mut pc);
            assert_eq!((pc.timer, cover.clock.is_some()), (timer, timer.is_some()));
        }
    }

    #[test]
    fn the_picture_is_always_as_large_as_the_cover() {
        let (mut pc, mut cover) = cover("{}");
        cover.sleep(&mut pc);
        let edge = pc.picture;
        // No screen of that size: the cover stays, and so does the picture's size. (Fake checks the rest.)
        for config in [
            r#"{"screenWidth":-5,"screenHeight":0}"#,
            r#"{"screenWidth":99999999999}"#,
        ] {
            pc.config = Some(Ok(config.into()));
            cover.reload(&mut pc);
            assert_eq!(pc.picture, edge);
            assert_eq!(pc.shown.as_ref().unwrap().0, area(EDGE));
        }
        // That size comes later.
        pc.config = Some(Ok(r#"{"screenWidth":640,"screenHeight":48}"#.into()));
        cover.reload(&mut pc);
        assert_eq!(pc.picture, edge);
        pc.screens.push(area("0,600,640,648"));
        let made = pc.pictures.len();
        cover.screens_changed(&mut pc);
        assert_eq!(pc.pictures.len(), made + 1);
        assert_eq!(pc.shown.as_ref().unwrap().0, area("0,600,640,648"));
        // Only moved: the same picture, drawn again.
        let repaints = pc.repaints;
        cover.screens_changed(&mut pc);
        assert_eq!(pc.pictures.len(), made + 1);
        assert_eq!(pc.repaints, repaints + 1);
    }

    #[test]
    fn a_hotkey_with_a_line_break_stays_one_line() {
        let (mut pc, mut cover) = cover("{}");
        pc.config = Some(Ok(r#"{"hotkey":"x1\nstate sleeping\r"}"#.into()));
        cover.reload(&mut pc);
        assert_eq!(
            pc.said(),
            [
                "error hotkey 'x1 state sleeping ' not understood",
                "info reloaded"
            ]
        );
    }

    // ---------- the clock ----------

    #[test]
    fn the_next_look_is_just_after_the_minute() {
        assert_eq!(until_next_minute(0, 0), 60_015);
        assert_eq!(until_next_minute(59, 999), 16);
        assert_eq!(until_next_minute(26, 500), 33_515);
        // Not that Windows would say so.
        assert_eq!(until_next_minute(u16::MAX, u16::MAX), 16);
    }

    #[test]
    fn the_separator_is_what_the_long_time_has_between_hours_and_minutes() {
        for (long_time, separator) in [
            ("h:mm:ss tt", ":"),
            ("HH:mm:ss", ":"),
            ("H.mm.ss", "."),
            ("HH'h'mm'm'ss", "h"),
            ("tt h:mm:ss", ":"),
            ("H 'h' mm", " h "),
            ("'hms' H-mm", "-"),
            ("Hmm", ""),
            ("HH", ""),
            ("", ""),
        ] {
            assert_eq!(time_separator(long_time), separator, "{long_time}");
        }
    }

    // ---------- the rest ----------

    #[test]
    fn a_line_is_a_command_or_nothing() {
        for (line, command) in [
            ("sleep", Some(Command::Sleep)),
            (" wake\t", Some(Command::Wake)),
            ("toggle", Some(Command::Toggle)),
            ("reload", Some(Command::Reload)),
            ("quit", Some(Command::Quit)),
            ("", None),
            ("Quit", None),
            ("sleep wake", None),
        ] {
            assert_eq!(parse_command(line), command, "{line:?}");
        }
    }

    #[test]
    fn odd_numbers_are_no_reason_to_end() {
        for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
            assert_eq!(whole(number), i32::MIN);
        }
        assert_eq!(whole(-0.9), 0);
        let largest = Rect {
            left: i32::MIN,
            top: i32::MIN,
            right: i32::MAX,
            bottom: i32::MAX,
        };
        assert_eq!(size_of(largest).width, i32::MAX);
    }

    /// Runs the harness for what it can only tell on the PC it runs on, and gives the folder with its answers.
    pub fn live(what: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("sleep{what}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let harness = concat!(env!("CARGO_MANIFEST_DIR"), r"\tools\sleep-golden.ps1");
        let ran = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", harness])
            .arg(what)
            .arg(&folder)
            .output()
            .unwrap();
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        folder
    }

    #[test]
    #[ignore = "compares with the script on this PC: takes a while, and depends on the PC's languages"]
    fn sleep_live_the_clock_reads_the_same_in_every_language() {
        let folder = live("-Languages");
        let texts = fs::read_to_string(folder.join("languages.txt")).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        let mut different = Vec::new();
        for line in texts.lines() {
            let part: Vec<&str> = line.split('\t').collect();
            let locale = windows::core::HSTRING::from(part[0]);
            let (time, date) = clock_texts(&system_time(part[1]), PCWSTR(locale.as_ptr()));
            if [time.as_str(), date.as_str()] != part[2..] {
                different.push(format!("{line}\t->\t{time}\t{date}"));
            }
        }
        let count = texts.lines().count();
        assert!(count > 5000, "{count}");
        assert!(
            different.is_empty(),
            "{} of {count}:\n{}",
            different.len(),
            different.join("\n")
        );
    }
}
