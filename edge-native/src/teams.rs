// edge-native teams [--process <name>]
// The Teams meeting bridge: reads the buttons of the Microsoft Teams meeting window through UI Automation (the
// accessibility API that screen readers use) and presses them, like teams-edge/helper/teams-uia.ps1. It sends no
// keystrokes and asks for no focus. What a program does with its window when one of its buttons is pressed this way is
// its own doing: Edge, which stands in for Teams in the tests, brings it to the front, for the script as well. What
// Teams does is not known here. Started and kept running by teams-edge/helper/index.js.
// --process is for the tests: the name of the process whose windows are looked at, "ms-teams" by default.
// stdin:  mute | video | hand | chat | share | leave | react <like|love|applause|wow|laugh>
// stdout: {"type":"meeting","inMeeting":true,"title":...,"isMuted":...,...,"raw":{...}}   when it is not the last one said
//         {"type":"meeting","inMeeting":false}
//         {"type":"log","msg":...}
//
// Two threads:
//   main    the thread that calls run(). It makes every call to UI Automation.
//   stdin   hands over the lines, and ends the process when stdin closes, also when the main thread is stuck
//
// The timing is the script's. The buttons it has are read every 400 ms. The windows are looked through for the meeting
// every 2 seconds, with every pass while there is no meeting, and right after a line from the helper. A window without
// a hang-up button is searched again only when it is new, when its title changed, or 30 seconds later: a search goes
// through everything in the window.
//
// Unlike the script:
//   - a line is handled when it arrives and the meeting is read right after, not at the next pass up to 400 ms later.
//     Only the very first look at the windows comes before the first line, and before the end of stdin: started with
//     stdin closed, it says what that look found, where the script says only that it started
//   - the windows come from Windows' own list (the visible ones that are not cloaked), and only Teams' are asked for
//     anything. The script has UI Automation ask every window of every app, with every look
//   - the seven buttons are found in one search of the window, not seven, and the choices of the reactions menu in one
//     instead of two and a call for every button's name. A button's name and whether it is enabled are read in one call
//   - a meeting window that is gone is noticed with the next pass, which then looks through the windows at once, and
//     once more when the window it found is gone as well. The script goes on for up to 2 seconds with a meeting
//     without a title and without buttons
//   - buttons that are gone, because Teams drew its toolbar again, are looked for again in that pass. The script holds
//     on to them, says empty names and "can't" for everything, and looks again only after a press has failed: so here
//     a press of a button that is gone for good says "no ... button" where the script says "couldn't press"
//   - a window that can't be read or searched is passed over, and the meeting's own is kept as it is. In the script
//     the failed call ends the look at the windows: it says "not in a meeting" for that pass, whatever the other
//     windows hold
//   - a window that was searched and is closed is forgotten after 30 seconds. The script keeps every one it ever
//     searched
//   - a meeting that differs from the last one said only in upper and lower case is said too
//   - the name of the meeting is said as it is in the window's title. The script is handed the title without the
//     first "&" in it by .NET's UI Automation, as was seen with a window of Edge: to the script "Q&A session" is
//     "QA session", "R&D & Sales" is "RD & Sales" and "A && B" is "A & B"
//   - the words of a line, the names of the reactions and the titles of searched windows are compared one character at
//     a time, upper and lower case alike. The script compares them by the rules of the PC's language, which take no
//     notice of characters that don't show (a soft hyphen in "Li-ke")
//   - what went wrong is said in the words of Windows or .NET for it, without PowerShell's `Exception calling "Invoke"
//     with "0" argument(s): "..."` around them. A press of a button that is disabled is "The operation is not allowed
//     on a nonenabled element." where the script has "Unrecognized error."
//   - UI Automation gets 2 seconds to reach a window and 10 for a call. The script waits for as long as Teams hangs,
//     and presses then. A meeting window whose buttons the bridge has and that does not answer in time is not asked
//     for more in that pass, and is kept: nothing is said of it until it answers again or is gone, and a press in that
//     time fails and says so ("The operation has timed out."). A window that has a hang-up button, but gives no answer
//     in time when it is first searched for its seven buttons, is no meeting yet: "not in a meeting" is said, and it
//     is searched again two seconds after that search gave up, not with the next pass
//   - when Teams ends in the middle of a reaction, it says at once that the command failed: `command 'react like'
//     failed: Catastrophic failure (0x8000FFFF)` with Edge in the place of Teams. The script looks for the reaction
//     for its 2.5 seconds, and then says `reaction 'Like' not found in the reactions menu` and that it couldn't press
//     'react'
//   - the time between looks is counted by a clock that a change of the PC's time does not move
//   - its memory is weighed every 30 seconds as in the script, but nothing is collected (there is no collector), and
//     it ends itself to be started again at 100 MB without a meeting or 300 MB with one, not at 400 and 1500. It
//     normally has a few MB
//   - the lines it writes end with a line feed, without a carriage return before it

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{self, BufRead};
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{Error, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition,
    IUIAutomationElement, IUIAutomationElementArray, IUIAutomationInvokePattern,
    IUIAutomationTogglePattern, TreeScope_Descendants, UIA_AutomationIdPropertyId,
    UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UIA_InvokePatternId,
    UIA_IsEnabledPropertyId, UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_TogglePatternId,
    UIA_E_ELEMENTNOTAVAILABLE, UIA_E_ELEMENTNOTENABLED, UIA_E_TIMEOUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
};

use crate::deck::lines_of;
use crate::failure::Failure;
use crate::process::process_name;
use crate::text::{lower, same_ignoring_case};
use crate::write_line;

/// How long the main thread gets to end by itself once stdin is closed.
const EXIT_GRACE: Duration = Duration::from_secs(5);
/// The buttons are read this often.
const PASS_EVERY: Duration = Duration::from_millis(400);
/// In a meeting, the windows are looked through this often.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// A window without a hang-up button is searched again after this long.
const SEARCH_AGAIN: Duration = Duration::from_secs(30);
/// The reactions menu is looked at this often once it was asked for, for this long.
const MENU_LOOK_EVERY: Duration = Duration::from_millis(150);
const MENU_WAIT: Duration = Duration::from_millis(2500);
/// Its own memory is weighed this often.
const WEIGH_EVERY: Duration = Duration::from_secs(30);
/// With more than this it ends itself, and the helper starts it again: without a meeting, and at any time.
const HEAVY_WITHOUT_MEETING_MB: u64 = 100;
const HEAVY_MB: u64 = 300;
/// What UI Automation gets to reach a window, and for one call to it.
const CONNECTION_TIMEOUT_MS: u32 = 2000;
const TRANSACTION_TIMEOUT_MS: u32 = 10_000;

const DEFAULT_PROCESS: &str = "ms-teams";
const STARTED: &str = "Teams UI Automation bridge started";
const NOT_IN_MEETING: &str = r#"{"type":"meeting","inMeeting":false}"#;
const HANG_UP_ID: &str = "hangup-button";
/// .NET's words for what UI Automation says of something that is gone, is disabled, can't be pressed that way or
/// takes too long: the script's log has them.
const NOT_AVAILABLE: &str =
    "The target element corresponds to UI that is no longer available (for example, the parent window has closed).";
const NOT_ENABLED: &str = "The operation is not allowed on a nonenabled element.";
const NO_PATTERN: &str = "Unsupported Pattern.";
const TIMED_OUT: &str = "The operation has timed out.";
/// What PowerShell says when the script looks up the reaction of a line that names none.
const NO_REACTION_NAMED: &str = "Index operation failed; the array index evaluated to null.";

/// Parses the arguments after `teams` into the name of the process to look at. Pure: no call to Windows.
pub fn parse_args<I: Iterator<Item = String>>(mut args: I) -> Result<String, String> {
    let mut process = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--process" if process.is_some() => return Err("--process was given twice".into()),
            "--process" => match args.next() {
                Some(name) if !name.is_empty() => process = Some(name),
                _ => return Err("--process needs the name of a process".into()),
            },
            other => return Err(format!("unexpected argument \"{other}\" after teams")),
        }
    }
    Ok(process.unwrap_or_else(|| DEFAULT_PROCESS.into()))
}

// ---------- what the script's comparisons see ----------

/// A character as the script's comparisons see it when they ignore case: in lower case, one character for one. The
/// dotted capital I of Turkish, whose lower case is two characters elsewhere, is an "i" to .NET.
fn fold(c: char) -> char {
    match c {
        '\u{130}' => 'i',
        c => lower(c),
    }
}

fn folded(text: &str) -> String {
    text.chars().map(fold).collect()
}

/// Whether two words are the same to the script where it compares whole words: upper and lower case alike, one
/// character for one, and a dotted capital I is no "i".
fn same_word(a: &str, b: &str) -> bool {
    a.chars().map(lower).eq(b.chars().map(lower))
}

/// The name of the meeting in its window's title: without " | Microsoft Teams" at the end, and without the white space
/// around that. The script cuts it with the regular expression `\s*\|\s*Microsoft Teams\s*$`, upper and lower case
/// alike.
fn meeting_title(window_title: &str) -> &str {
    const SUFFIX: &str = "microsoft teams";
    let rest = window_title.trim_end();
    let Some((at, _)) = rest.char_indices().rev().nth(SUFFIX.len() - 1) else {
        return window_title;
    };
    if folded(&rest[at..]) != SUFFIX {
        return window_title;
    }
    match rest[..at].trim_end().strip_suffix('|') {
        Some(name) => name.trim_end(),
        None => window_title,
    }
}

// What the names of the buttons say, as the script reads them: each says what a press would do.

/// `^(?i)unmute`
fn is_muted(mic: &str) -> bool {
    folded(mic).starts_with("unmute")
}

/// `(?i)turn camera off|stop video|camera off$`. The `$` is also before a line feed that ends the name.
fn is_video_on(cam: &str) -> bool {
    let cam = folded(cam);
    cam.contains("turn camera off")
        || cam.contains("stop video")
        || cam
            .strip_suffix('\n')
            .unwrap_or(&cam)
            .ends_with("camera off")
}

/// `(?i)lower`
fn is_hand_raised(hand: &str) -> bool {
    folded(hand).contains("lower")
}

/// `(?i)stop`
fn is_sharing(share: &str) -> bool {
    folded(share).contains("stop")
}

/// `(?i)unread|new message`
fn has_unread_messages(chat: &str) -> bool {
    let chat = folded(chat);
    chat.contains("unread") || chat.contains("new message")
}

/// Whether a button or menu item of this name is the reaction that is wanted: the script's
/// `$n -eq $want -or $n -like "$want reaction*" -or $n -like "*$want" -and $n.Length -lt 30`. PowerShell's -and and
/// -or count the same and go from left to right, so the length is asked of all three.
fn is_reaction(name: &str, want: &str) -> bool {
    let (name, want) = (folded(name), folded(want));
    (name == want || name.starts_with(&format!("{want} reaction")) || name.ends_with(&want))
        && name.encode_utf16().count() < 30
}

// ---------- the lines it writes ----------

/// Appends `text` to `out` as Windows PowerShell 5.1's ConvertTo-Json writes a string: it also escapes ' < > & and the
/// three characters that end a line outside ASCII.
fn push_text(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0'..='\u{1f}' | '\'' | '<' | '>' | '&' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn log_line(text: &str) -> String {
    let mut line = String::from(r#"{"type":"log","msg":"#);
    push_text(&mut line, text);
    line.push('}');
    line
}

/// What a press of it is called on stdin.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Key {
    Mute,
    Video,
    Hand,
    React,
    Chat,
    Share,
    Leave,
}

/// The buttons by what Teams calls them (their AutomationId), in the order of Key.
const BUTTONS: [(Key, &str, &str); 7] = [
    (Key::Mute, "mute", "microphone-button"),
    (Key::Video, "video", "video-button"),
    (Key::Hand, "hand", "raisehands-button"),
    (Key::React, "react", "reaction-menu-button"),
    (Key::Chat, "chat", "chat-button"),
    (Key::Share, "share", "share-button"),
    (Key::Leave, "leave", HANG_UP_ID),
];

/// What the widget calls the reactions, and what their buttons in Teams' menu are called.
const REACTIONS: [(&str, &str); 5] = [
    ("like", "Like"),
    ("love", "Heart"),
    ("applause", "Applause"),
    ("wow", "Surprised"),
    ("laugh", "Laugh"),
];

/// A button's name and whether it is enabled. A button that is not there has no name and is not enabled.
type Seen = [(String, bool); BUTTONS.len()];

/// The line for a meeting, with the keys in the script's order.
fn meeting_line(window_title: &str, seen: &Seen) -> String {
    let name = |key: Key| seen[key as usize].0.as_str();
    let can = |key: Key| seen[key as usize].1;
    let (mic, cam, hand, share, chat) = (
        name(Key::Mute),
        name(Key::Video),
        name(Key::Hand),
        name(Key::Share),
        name(Key::Chat),
    );
    let mut line = String::from(r#"{"type":"meeting","inMeeting":true,"title":"#);
    push_text(&mut line, meeting_title(window_title));
    for (key, value) in [
        ("isMuted", is_muted(mic)),
        ("isVideoOn", is_video_on(cam)),
        ("isHandRaised", is_hand_raised(hand)),
        ("isSharing", is_sharing(share)),
        ("hasUnreadMessages", has_unread_messages(chat)),
        ("canToggleMute", can(Key::Mute)),
        ("canToggleVideo", can(Key::Video)),
        ("canToggleHand", can(Key::Hand)),
        ("canReact", can(Key::React)),
        ("canToggleChat", can(Key::Chat)),
        ("canToggleShareTray", can(Key::Share)),
        ("canLeave", can(Key::Leave)),
    ] {
        line.push_str(&format!(",\"{key}\":{value}"));
    }
    line.push_str(",\"raw\":{");
    for (key, value) in [
        ("mic", mic),
        ("cam", cam),
        ("hand", hand),
        ("share", share),
        ("chat", chat),
    ] {
        if key != "mic" {
            line.push(',');
        }
        line.push_str(&format!("\"{key}\":"));
        push_text(&mut line, value);
    }
    line.push_str("}}");
    line
}

// ---------- the PC ----------

/// Why a window or a button could not be read.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Unread {
    /// It is not there any more.
    Gone,
    /// It did not answer in time.
    Hung,
    Other,
}

/// What the bridge needs of the PC. The real one is WindowsPc; the tests have a made-up one.
trait Pc {
    /// A button or a menu item that was found in a window.
    type Button: Clone;

    /// Writes a line to stdout.
    fn say(&mut self, line: &str);
    /// The time since some moment before the first call.
    fn now(&mut self) -> Duration;
    fn wait(&mut self, time: Duration);
    /// The windows of Teams on the desktop, the one in front first.
    fn windows(&mut self) -> Vec<isize>;
    fn title(&mut self, window: isize) -> Result<String, Unread>;
    /// Whether there is a hang-up button somewhere in the window: then it is a meeting.
    fn has_hang_up(&mut self, window: isize) -> Result<bool, Failure>;
    /// Everything in the window that has the AutomationId of one of the seven buttons, with that id, in the order
    /// it is in the window.
    fn buttons(&mut self, window: isize) -> Result<Vec<(String, Self::Button)>, Failure>;
    /// A button's name and whether it is enabled, as they are now.
    fn read(&mut self, button: &Self::Button) -> Result<(String, bool), Unread>;
    /// Presses it the way a button is pressed. None when it is not to be pressed that way.
    fn invoke(&mut self, button: &Self::Button) -> Option<Result<(), Failure>>;
    /// Presses it the way a switch is.
    fn toggle(&mut self, button: &Self::Button) -> Result<(), Failure>;
    /// All buttons in the window, then all menu items, each kind in the order it is in the window, with their names.
    fn choices(&mut self, window: isize) -> Result<Vec<(String, Self::Button)>, Failure>;
    /// The memory that is this process's own, in MB.
    fn megabytes(&mut self) -> u64;
}

// ---------- the bridge ----------

/// What reading the meeting's window gave.
enum Read {
    /// The line for the meeting as it is.
    Line(String),
    /// The window does not answer in time, or its buttons are just being made anew: there is nothing to say.
    Nothing,
    /// The window is not there any more.
    Gone,
}

struct Bridge<B> {
    /// The meeting's window.
    window: Option<isize>,
    /// Its buttons, in the order of Key. None: there was none when they were looked for.
    buttons: [Option<B>; BUTTONS.len()],
    /// When the windows were last looked through. None: they are at the next pass.
    looked: Option<Duration>,
    /// The last look found a window with a hang-up button that could not be searched for its buttons: there is no
    /// meeting, and still the windows are not looked through with every pass.
    unsearched: bool,
    /// The windows that were searched and had no hang-up button: their title then, and when.
    searched: HashMap<isize, (String, Duration)>,
    /// The meeting as it was last said.
    last: String,
    /// When the memory was last weighed.
    weighed: Duration,
}

impl<B: Clone> Bridge<B> {
    fn start(pc: &mut impl Pc<Button = B>) -> Self {
        pc.say(&log_line(STARTED));
        Self {
            window: None,
            buttons: Default::default(),
            looked: None,
            unsearched: false,
            searched: HashMap::new(),
            last: String::new(),
            weighed: pc.now(),
        }
    }

    fn log(&mut self, pc: &mut impl Pc<Button = B>, text: &str) {
        pc.say(&log_line(text));
    }

    fn leave_window(&mut self) {
        self.window = None;
        self.buttons = Default::default();
    }

    /// The first window of Teams that has a hang-up button, the one in front first.
    fn find_meeting_window(
        &mut self,
        pc: &mut impl Pc<Button = B>,
        now: Duration,
    ) -> Option<isize> {
        let windows = pc.windows();
        // What was searched too long ago to count is only kept for the windows that are still there.
        self.searched.retain(|window, (_, at)| {
            now.saturating_sub(*at) < SEARCH_AGAIN || windows.contains(window)
        });
        for window in windows {
            let current = self.window == Some(window);
            let title = match pc.title(window) {
                Ok(title) => title,
                // The meeting's window does not answer in time: it is kept until it does, or is gone.
                Err(Unread::Hung) if current => return Some(window),
                Err(_) => continue,
            };
            // Searching a window goes through everything in it, so that is only done when it is new, when its title
            // changed, or 30 seconds after the last time.
            if let Some((seen, at)) = self.searched.get(&window) {
                if same_word(seen, &title) && now.saturating_sub(*at) < SEARCH_AGAIN {
                    continue;
                }
            }
            match pc.has_hang_up(window) {
                Ok(true) => {
                    self.searched.remove(&window);
                    return Some(window);
                }
                Ok(false) => {
                    self.searched.insert(window, (title, now));
                }
                // It is searched again at the next look. Until then the meeting stays where it is.
                Err(_) if current => return Some(window),
                Err(_) => {}
            }
        }
        None
    }

    /// Looks for the seven buttons in the meeting's window. Of two with the same id the first one counts. When the
    /// window can't be searched, the buttons stay as they are.
    fn find_buttons(&mut self, pc: &mut impl Pc<Button = B>) -> Result<(), Failure> {
        let found = match self.window {
            Some(window) => pc.buttons(window)?,
            None => Vec::new(),
        };
        self.buttons = Default::default();
        for (id, button) in found {
            if let Some(slot) = BUTTONS
                .iter()
                .position(|(_, _, known)| *known == id)
                .map(|at| &mut self.buttons[at])
                .filter(|slot| slot.is_none())
            {
                *slot = Some(button);
            }
        }
        Ok(())
    }

    /// Looks through the windows for the meeting: it comes and goes with the calls.
    fn look(&mut self, pc: &mut impl Pc<Button = B>, now: Duration) {
        self.looked = Some(now);
        self.unsearched = false;
        match self.find_meeting_window(pc, now) {
            None => self.leave_window(),
            Some(window) => {
                if self.window != Some(window) || self.buttons[Key::Leave as usize].is_none() {
                    self.window = Some(window);
                    if self.find_buttons(pc).is_err() {
                        // It has a hang-up button, so it is not one of the windows that are left alone for 30 seconds.
                        // But a search that is not answered takes as long as it gets: it is searched again with the
                        // next look, two seconds from now, and not with the next pass.
                        self.leave_window();
                        self.unsearched = true;
                        self.looked = Some(pc.now());
                    }
                }
            }
        }
    }

    /// The buttons as they are now. The error is for one that is gone or does not answer in time: then the rest is not
    /// asked.
    fn glance(&self, pc: &mut impl Pc<Button = B>) -> Result<Seen, Unread> {
        let mut seen = Seen::default();
        for (button, seen) in self.buttons.iter().zip(&mut seen) {
            let Some(button) = button else {
                continue;
            };
            match pc.read(button) {
                Ok(read) => *seen = read,
                // It has no name and can't be pressed, as for the script.
                Err(Unread::Other) => {}
                Err(why) => return Err(why),
            }
        }
        Ok(seen)
    }

    /// Reads the meeting in `window`.
    fn read(&mut self, pc: &mut impl Pc<Button = B>, window: isize) -> Read {
        let title = match pc.title(window) {
            Ok(title) => title,
            Err(Unread::Gone) => return Read::Gone,
            Err(Unread::Hung) => return Read::Nothing,
            // It is empty, as it is for the script.
            Err(Unread::Other) => String::new(),
        };
        let mut seen = self.glance(pc);
        if seen == Err(Unread::Gone) {
            // Teams made its buttons anew: the old ones are of no use any more. Whether there still is a meeting
            // without them is for the next look at the windows to say.
            if self.find_buttons(pc).is_err() {
                return Read::Nothing;
            }
            seen = self.glance(pc);
        }
        match seen {
            Ok(seen) => Read::Line(meeting_line(&title, &seen)),
            Err(_) => Read::Nothing,
        }
    }

    /// The line for what there is now. None when the meeting's window does not say.
    fn state(&mut self, pc: &mut impl Pc<Button = B>) -> Option<String> {
        let now = pc.now();
        let mut looks = 0;
        if (self.window.is_none() && !self.unsearched)
            || self
                .looked
                .is_none_or(|at| now.saturating_sub(at) >= LOOK_EVERY)
        {
            self.look(pc, now);
            looks = 1;
        }
        while let Some(window) = self.window {
            match self.read(pc, window) {
                Read::Line(line) => return Some(line),
                Read::Nothing => return None,
                Read::Gone => {}
            }
            // The window is gone. There may be another meeting, which is looked for at once: also when the windows
            // were just looked through, and this one closed right after.
            self.leave_window();
            if looks == 2 {
                break;
            }
            self.look(pc, now);
            looks += 1;
        }
        Some(NOT_IN_MEETING.into())
    }

    /// One pass: says the meeting as it is now, unless that was the last thing said of it.
    fn pass(&mut self, pc: &mut impl Pc<Button = B>) {
        if let Some(state) = self.state(pc).filter(|state| *state != self.last) {
            pc.say(&state);
            self.last = state;
        }
    }

    /// Presses a button: as a button where it takes that, else as a switch. `word` is what the helper called it.
    /// Whether it was pressed; the error is for a window that can't be searched for its buttons any more.
    fn press(
        &mut self,
        pc: &mut impl Pc<Button = B>,
        key: Key,
        word: &str,
    ) -> Result<bool, Failure> {
        if self.buttons[key as usize].is_none() {
            self.find_buttons(pc)?;
        }
        let Some(button) = self.buttons[key as usize].clone() else {
            self.log(pc, &format!("no '{word}' button in the meeting window"));
            return Ok(false);
        };
        let pressed = match pc.invoke(&button) {
            Some(pressed) => pressed,
            None => pc.toggle(&button),
        };
        match pressed {
            Ok(()) => Ok(true),
            Err(Failure(why)) => {
                self.log(pc, &format!("couldn't press '{word}': {why}"));
                self.find_buttons(pc)?;
                Ok(false)
            }
        }
    }

    /// Opens the reactions menu and presses the reaction in it. `word` is None for a line without one, which is an
    /// error in the script too.
    fn react(&mut self, pc: &mut impl Pc<Button = B>, word: Option<&str>) -> Result<(), Failure> {
        let word = word.ok_or_else(|| Failure(NO_REACTION_NAMED.into()))?;
        let Some((_, want)) = REACTIONS.iter().find(|(known, _)| same_word(known, word)) else {
            return Ok(());
        };
        if !self.press(pc, Key::React, "react")? {
            return Ok(());
        }
        // The menu takes a moment to be there.
        let from = pc.now();
        while pc.now().saturating_sub(from) < MENU_WAIT {
            pc.wait(MENU_LOOK_EVERY);
            let Some(window) = self.window else {
                return Ok(());
            };
            for (name, choice) in pc.choices(window)? {
                if is_reaction(&name, want) && matches!(pc.invoke(&choice), Some(Ok(()))) {
                    return Ok(());
                }
            }
        }
        self.log(
            pc,
            &format!("reaction '{want}' not found in the reactions menu"),
        );
        // Closes the menu again.
        self.press(pc, Key::React, "react")?;
        Ok(())
    }

    /// A line from the helper. Anything that is no command is ignored, but the windows are looked through at the next
    /// pass after any line.
    fn line(&mut self, pc: &mut impl Pc<Button = B>, line: &str) {
        let mut parts = line.trim().split(' ');
        let word = parts.next().unwrap_or_default();
        let done = if same_word(word, "react") {
            self.react(pc, parts.next())
        } else if let Some((key, _, _)) =
            BUTTONS.iter().find(|(_, known, _)| same_word(known, word))
        {
            self.press(pc, *key, word).map(|_| ())
        } else {
            Ok(())
        };
        if let Err(Failure(why)) = done {
            self.log(pc, &format!("command '{line}' failed: {why}"));
        }
        self.looked = None;
    }

    /// Weighs the bridge's own memory every 30 seconds. True when it is so much that the bridge is to end: the
    /// helper starts it again. UI Automation kept memory in the script; nothing of that kind was seen here, and this
    /// makes sure that it can never grow without end.
    fn too_heavy(&mut self, pc: &mut impl Pc<Button = B>) -> bool {
        let now = pc.now();
        if now.saturating_sub(self.weighed) < WEIGH_EVERY {
            return false;
        }
        self.weighed = now;
        let mb = pc.megabytes();
        let heavy = (mb > HEAVY_WITHOUT_MEETING_MB && self.window.is_none()) || mb > HEAVY_MB;
        if heavy {
            self.log(pc, &format!("recycling at {mb} MB"));
        }
        heavy
    }
}

// ---------- Windows ----------

struct WindowsPc {
    uia: IUIAutomation2,
    /// What is read of everything that is found or read again: its name, whether it is enabled, its AutomationId
    /// and what kind of control it is. They come with it, in the same call.
    read: IUIAutomationCacheRequest,
    hang_up: IUIAutomationCondition,
    seven_buttons: IUIAutomationCondition,
    buttons_and_menu_items: IUIAutomationCondition,
    /// The name of Teams' process.
    process: String,
    started: Instant,
}

/// A failed call in words: .NET's where the script's log has them, else Windows' own.
fn words(error: Error) -> Failure {
    match error.code().0 as u32 {
        UIA_E_ELEMENTNOTAVAILABLE => Failure(NOT_AVAILABLE.into()),
        UIA_E_ELEMENTNOTENABLED => Failure(NOT_ENABLED.into()),
        UIA_E_TIMEOUT => Failure(TIMED_OUT.into()),
        _ => error.into(),
    }
}

fn unread(error: &Error) -> Unread {
    match error.code().0 as u32 {
        UIA_E_ELEMENTNOTAVAILABLE => Unread::Gone,
        UIA_E_TIMEOUT => Unread::Hung,
        _ => Unread::Other,
    }
}

/// What a search found. One that finds nothing hands back nothing, which comes through as an error without a code.
fn found<T>(search: windows::core::Result<T>) -> Result<Option<T>, Failure> {
    match search {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.code().is_ok() => Ok(None),
        Err(error) => Err(words(error)),
    }
}

fn hwnd(window: isize) -> HWND {
    HWND(window as *mut c_void)
}

/// Windows calls this for every window. `windows` is the list that EnumWindows was given.
unsafe extern "system" fn window_listed(window: HWND, windows: LPARAM) -> BOOL {
    // SAFETY: it points to the Vec in desktop_windows, which waits for the last of these calls.
    unsafe { &mut *(windows.0 as *mut Vec<isize>) }.push(window.0 as isize);
    true.into()
}

/// The windows on the desktop as UI Automation lists them, the one in front first: those that are visible and not
/// cloaked (a window on another virtual desktop is).
fn desktop_windows() -> Vec<isize> {
    let mut windows: Vec<isize> = Vec::new();
    // SAFETY: the calls back are made before this returns, so the list outlives them, and nothing else uses it in
    // the meantime. A list that Windows cuts short is used as it is.
    let _ = unsafe { EnumWindows(Some(window_listed), LPARAM(&raw mut windows as isize)) };
    windows.retain(|&window| {
        let mut cloaked = 0u32;
        // SAFETY: plain calls; the attribute is as large as the call is told. A window that is gone is refused.
        unsafe {
            IsWindowVisible(hwnd(window)).as_bool()
                && (DwmGetWindowAttribute(
                    hwnd(window),
                    DWMWA_CLOAKED,
                    (&raw mut cloaked).cast(),
                    4,
                )
                .is_err()
                    || cloaked == 0)
        }
    });
    windows
}

fn process_id(window: isize) -> u32 {
    let mut pid = 0;
    // SAFETY: a plain call; the number is ours to be written to.
    unsafe { GetWindowThreadProcessId(hwnd(window), Some(&mut pid)) };
    pid
}

/// Of the windows, each with the id of its process, those of Teams: of a process of Teams' name, upper and lower case
/// alike. No other window is ever read, searched or pressed. `name_of` says the name of a running process, and is
/// asked once for each, with every list anew: a process that ended can leave its id to another. Pure: no call to
/// Windows.
fn teams_windows(
    windows: impl IntoIterator<Item = (isize, u32)>,
    process: &str,
    mut name_of: impl FnMut(u32) -> Option<String>,
) -> Vec<isize> {
    let mut teams: HashMap<u32, bool> = HashMap::new();
    windows
        .into_iter()
        .filter(|&(_, pid)| {
            *teams.entry(pid).or_insert_with(|| {
                name_of(pid).is_some_and(|name| same_ignoring_case(&name, process))
            })
        })
        .map(|(window, _)| window)
        .collect()
}

impl WindowsPc {
    /// COM has to be there on this thread.
    fn new(process: String) -> Result<Self, Failure> {
        let id = |id: &str| VARIANT::from(id);
        // SAFETY: plain calls, on the one thread that uses these objects.
        unsafe {
            let uia: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            // A Teams that hangs can hold up a call for this long, and no longer.
            uia.SetConnectionTimeout(CONNECTION_TIMEOUT_MS)?;
            uia.SetTransactionTimeout(TRANSACTION_TIMEOUT_MS)?;
            let read = uia.CreateCacheRequest()?;
            for property in [
                UIA_NamePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_AutomationIdPropertyId,
                UIA_ControlTypePropertyId,
            ] {
                read.AddProperty(property)?;
            }
            let with_id = |name: &str| -> windows::core::Result<Option<IUIAutomationCondition>> {
                Ok(Some(uia.CreatePropertyCondition(
                    UIA_AutomationIdPropertyId,
                    &id(name),
                )?))
            };
            let mut seven = Vec::new();
            for (_, _, name) in BUTTONS {
                seven.push(with_id(name)?);
            }
            let of_kind = |kind: i32| {
                uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind))
            };
            Ok(Self {
                hang_up: uia
                    .CreatePropertyCondition(UIA_AutomationIdPropertyId, &id(HANG_UP_ID))?,
                seven_buttons: uia.CreateOrConditionFromNativeArray(&seven)?,
                buttons_and_menu_items: uia.CreateOrCondition(
                    &of_kind(UIA_ButtonControlTypeId.0)?,
                    &of_kind(UIA_MenuItemControlTypeId.0)?,
                )?,
                read,
                uia,
                process,
                started: Instant::now(),
            })
        }
    }

    /// Everything in a window that a condition is true of, each with what `read` names.
    fn all(
        &self,
        window: isize,
        condition: &IUIAutomationCondition,
    ) -> Result<Vec<IUIAutomationElement>, Failure> {
        // SAFETY: plain calls, on the one thread that uses these objects.
        unsafe {
            let window = self.uia.ElementFromHandle(hwnd(window)).map_err(words)?;
            let Some(array): Option<IUIAutomationElementArray> =
                found(window.FindAllBuildCache(TreeScope_Descendants, condition, &self.read))?
            else {
                return Ok(Vec::new());
            };
            let mut all = Vec::new();
            for index in 0..array.Length().map_err(words)? {
                all.push(array.GetElement(index).map_err(words)?);
            }
            Ok(all)
        }
    }
}

/// A text that came with an element. One that did not come is empty.
fn text(read: windows::core::Result<windows::core::BSTR>) -> String {
    read.map(|text| String::from_utf16_lossy(&text))
        .unwrap_or_default()
}

impl Pc for WindowsPc {
    type Button = IUIAutomationElement;

    fn say(&mut self, line: &str) {
        write_line(io::stdout(), line);
    }

    fn now(&mut self) -> Duration {
        self.started.elapsed()
    }

    fn wait(&mut self, time: Duration) {
        thread::sleep(time);
    }

    fn windows(&mut self) -> Vec<isize> {
        let windows = desktop_windows()
            .into_iter()
            .map(|window| (window, process_id(window)));
        teams_windows(windows, &self.process, process_name)
    }

    fn title(&mut self, window: isize) -> Result<String, Unread> {
        // SAFETY: plain calls, on the one thread that uses these objects.
        let title = unsafe {
            self.uia
                .ElementFromHandleBuildCache(hwnd(window), &self.read)
                .and_then(|window| window.CachedName())
        };
        title
            .map(|title| String::from_utf16_lossy(&title))
            .map_err(|error| {
                // SAFETY: a plain call.
                if unsafe { IsWindow(Some(hwnd(window))) }.as_bool() {
                    unread(&error)
                } else {
                    Unread::Gone
                }
            })
    }

    fn has_hang_up(&mut self, window: isize) -> Result<bool, Failure> {
        // SAFETY: plain calls, on the one thread that uses these objects.
        unsafe {
            let window = self.uia.ElementFromHandle(hwnd(window)).map_err(words)?;
            Ok(found(window.FindFirst(TreeScope_Descendants, &self.hang_up))?.is_some())
        }
    }

    fn buttons(&mut self, window: isize) -> Result<Vec<(String, Self::Button)>, Failure> {
        let all = self.all(window, &self.seven_buttons)?;
        // SAFETY: plain calls; the id came with the button.
        Ok(all
            .into_iter()
            .map(|button| (text(unsafe { button.CachedAutomationId() }), button))
            .collect())
    }

    fn read(&mut self, button: &Self::Button) -> Result<(String, bool), Unread> {
        // SAFETY: plain calls, on the one thread that uses these objects.
        unsafe {
            let now = button
                .BuildUpdatedCache(&self.read)
                .map_err(|error| unread(&error))?;
            // A button that is gone is still handed back, without its name and the rest.
            match (now.CachedName(), now.CachedIsEnabled()) {
                (Ok(name), Ok(enabled)) => Ok((String::from_utf16_lossy(&name), enabled.as_bool())),
                (Err(error), _) | (_, Err(error)) => Err(unread(&error)),
            }
        }
    }

    fn invoke(&mut self, button: &Self::Button) -> Option<Result<(), Failure>> {
        // SAFETY: plain calls, on the one thread that uses these objects.
        unsafe {
            match button.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                Ok(press) => Some(press.Invoke().map_err(words)),
                // Teams does not answer: asking it once more, as a switch, would take as long again.
                Err(error) if unread(&error) == Unread::Hung => Some(Err(words(error))),
                Err(_) => None,
            }
        }
    }

    fn toggle(&mut self, button: &Self::Button) -> Result<(), Failure> {
        // SAFETY: plain calls, on the one thread that uses these objects.
        unsafe {
            found(button.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId))?
                .ok_or_else(|| Failure(NO_PATTERN.into()))?
                .Toggle()
                .map_err(words)
        }
    }

    fn choices(&mut self, window: isize) -> Result<Vec<(String, Self::Button)>, Failure> {
        let all = self.all(window, &self.buttons_and_menu_items)?;
        // SAFETY: plain calls; the kind and the name came with each.
        let (buttons, menu_items): (Vec<_>, Vec<_>) = all.into_iter().partition(|choice| {
            unsafe { choice.CachedControlType() }.is_ok_and(|kind| kind == UIA_ButtonControlTypeId)
        });
        Ok(buttons
            .into_iter()
            .chain(menu_items)
            .map(|choice| (text(unsafe { choice.CachedName() }), choice))
            .collect())
    }

    fn megabytes(&mut self) -> u64 {
        private_bytes() >> 20
    }
}

/// The memory that is this process's alone, in bytes. 0 when Windows does not say.
fn private_bytes() -> u64 {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: the counters are as large as the call is told, and Windows fills in no more.
    let read = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        )
    };
    if read.as_bool() {
        memory.PrivateUsage as u64
    } else {
        0
    }
}

// ---------- running it ----------

enum Message {
    /// A line from stdin.
    Line(String),
    /// stdin is closed: the helper is gone or wants the bridge to stop.
    StdinClosed,
}

/// Hands every line from stdin to the main thread. When stdin closes the process ends, also when the main thread is
/// stuck in a call to Teams.
fn read_lines(to_main: Sender<Message>) {
    let mut stdin = io::stdin().lock();
    let mut read = Vec::new();
    let mut first = true;
    'lines: loop {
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
                for line in lines_of(text) {
                    if to_main.send(Message::Line(line)).is_err() {
                        break 'lines;
                    }
                }
            }
        }
    }
    let _ = to_main.send(Message::StdinClosed);
    thread::sleep(EXIT_GRACE);
    std::process::exit(0);
}

/// Runs the bridge until stdin closes.
pub fn run(process: String) -> ExitCode {
    let could_not_start = |why: &str| {
        write_line(
            io::stderr(),
            &format!("edge-native: teams could not start: {why}"),
        );
        ExitCode::from(1)
    };
    // No window is made and no message is waited for, so this thread needs no apartment of its own.
    // SAFETY: a plain call, before any other use of COM on this thread. It is never undone: the thread is the process's.
    if let Err(error) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
        return could_not_start(&Failure::from(error).0);
    }
    let mut pc = match WindowsPc::new(process) {
        Ok(pc) => pc,
        Err(Failure(why)) => return could_not_start(&format!("no UI Automation: {why}")),
    };
    let (to_main, messages) = mpsc::channel();
    let reader = thread::Builder::new().name("stdin".into());
    if let Err(error) = reader.spawn(move || read_lines(to_main)) {
        return could_not_start(&error.to_string());
    }

    let mut bridge = Bridge::start(&mut pc);
    loop {
        if bridge.too_heavy(&mut pc) {
            return ExitCode::SUCCESS;
        }
        bridge.pass(&mut pc);
        // The next pass is when it is time for it, or as soon as the lines that came are handled.
        let mut next = messages.recv_timeout(PASS_EVERY);
        while let Ok(message) = next {
            match message {
                Message::Line(line) => bridge.line(&mut pc, &line),
                Message::StdinClosed => return ExitCode::SUCCESS,
            }
            next = messages.try_recv().map_err(|_| RecvTimeoutError::Timeout);
        }
        if matches!(next, Err(RecvTimeoutError::Disconnected)) {
            return ExitCode::SUCCESS;
        }
    }
}

// ---------- tests ----------
// No test looks at a window or presses anything, but for the ones at the end, which are not run with the others: the
// PC is made up. testdata/teams-golden.txt is what the script itself said, searched and pressed on the same made-up PC:
// tools/teams-golden.ps1 runs the script's own code to write it.

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const GOLDEN: &str = include_str!("../testdata/teams-golden.txt");

    /// The sessions of the golden file in which the bridge does better than the script on purpose. The tests of the
    /// names below say how.
    const NOT_AS_THE_SCRIPT: [&str; 7] = [
        "the-meeting-window-closes",
        "the-buttons-are-made-anew",
        "one-button-is-gone",
        "one-of-two-meetings-closes",
        "the-meeting-ends-in-its-window",
        "a-name-changes-only-the-case-of-its-letters",
        "words-with-letters-that-do-not-show",
    ];

    /// A field of the golden file as the text it stands for. Half of a character that takes two, alone, is what
    /// Windows writes for it on stdout.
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
                c => {
                    let mut two = [0; 2];
                    let (last, first) = c.encode_utf16(&mut two).split_last().unwrap();
                    units.extend(first);
                    *last
                }
            };
            units.push(unit);
        }
        String::from_utf16_lossy(&units)
    }

    /// The golden file's lines of one kind, each in its parts after the first.
    fn golden(kind: &str) -> impl Iterator<Item = Vec<String>> + '_ {
        GOLDEN
            .lines()
            .filter_map(move |line| line.strip_prefix(kind)?.strip_prefix('\t'))
            .map(|line| line.split('\t').map(field).collect())
    }

    // ---------- the made-up PC (the harness's World, again) ----------

    #[derive(Default)]
    struct Thing {
        id: u32,
        window: isize,
        kind: String,
        automation_id: String,
        name: String,
        enabled: bool,
        invoke: bool,
        toggle: bool,
        hidden: bool,
        gone: bool,
        fails: bool,
    }

    #[derive(Default)]
    struct Fake {
        /// In ms. It only moves when the bridge waits or the test says so.
        clock: u64,
        pids: Vec<u32>,
        /// hwnd, pid and title, the one in front first.
        windows: Vec<(isize, u32, String)>,
        things: Vec<Thing>,
        /// What the bridge said, searched and pressed.
        did: Vec<String>,
        /// What is to happen, and when.
        due: Vec<(u64, String)>,
        /// What happens when something is pressed, and how much later.
        rules: HashMap<u32, Vec<(u64, String)>>,
        megabytes: u64,
        /// Windows that do not answer in time, and windows whose search fails.
        hung: Vec<isize>,
        broken: Vec<isize>,
        /// Windows whose seven buttons are not found in time: that search takes the ten seconds it gets, and fails.
        slow: Vec<isize>,
        /// How often a title or a button was read.
        reads: usize,
    }

    impl Fake {
        fn thing(&mut self, id: &str) -> &mut Thing {
            let id: u32 = id.parse().unwrap();
            self.things
                .iter_mut()
                .find(|thing| thing.id == id)
                .unwrap_or_else(|| panic!("no element {id}"))
        }

        fn is_open(&self, window: isize) -> bool {
            self.windows.iter().any(|(hwnd, ..)| *hwnd == window)
        }

        /// One thing that happens on the made-up PC: a line of the golden file.
        fn happen(&mut self, line: &str) {
            let raw: Vec<&str> = line.split('\t').collect();
            let f: Vec<String> = raw.iter().map(|part| field(part)).collect();
            let number = |text: &String| text.parse::<isize>().unwrap();
            match f[0].as_str() {
                "procs" => self.pids = f[1..].iter().map(|pid| pid.parse().unwrap()).collect(),
                "window" => {
                    assert!(!self.is_open(number(&f[1])), "{line}");
                    self.windows
                        .push((number(&f[1]), f[2].parse().unwrap(), f[3].clone()));
                }
                "front" => {
                    let at = self
                        .windows
                        .iter()
                        .position(|(hwnd, ..)| *hwnd == number(&f[1]))
                        .unwrap();
                    let window = self.windows.remove(at);
                    self.windows.insert(0, window);
                }
                "close" => {
                    assert!(self.is_open(number(&f[1])), "{line}");
                    self.windows.retain(|(hwnd, ..)| *hwnd != number(&f[1]));
                    for thing in &mut self.things {
                        thing.gone |= thing.window == number(&f[1]);
                    }
                }
                "title" => {
                    self.windows
                        .iter_mut()
                        .find(|(hwnd, ..)| *hwnd == number(&f[1]))
                        .unwrap()
                        .2 = f[2].clone();
                }
                "element" => {
                    let id = f[1].parse().unwrap();
                    assert!(self.things.iter().all(|thing| thing.id != id), "{line}");
                    assert!(self.is_open(number(&f[2])), "{line}");
                    let flag = |flag| f[5].contains(flag);
                    self.things.push(Thing {
                        id,
                        window: number(&f[2]),
                        kind: f[3].clone(),
                        automation_id: if f[4] == "-" {
                            String::new()
                        } else {
                            f[4].clone()
                        },
                        name: f[6].clone(),
                        enabled: flag('e'),
                        invoke: flag('i'),
                        toggle: flag('t'),
                        hidden: flag('h'),
                        ..Default::default()
                    });
                }
                "name" => self.thing(&f[1]).name = f[2].clone(),
                "flip" => {
                    let thing = self.thing(&f[1]);
                    thing.name = if thing.name == f[2] {
                        f[3].clone()
                    } else {
                        f[2].clone()
                    };
                }
                "enabled" => self.thing(&f[1]).enabled = f[2] == "1",
                "fails" => self.thing(&f[1]).fails = f[2] == "1",
                "shown" => {
                    for id in &f[2..] {
                        let thing = self.thing(id);
                        thing.hidden = if f[1] == "x" {
                            !thing.hidden
                        } else {
                            f[1] == "0"
                        };
                    }
                }
                "gone" => {
                    for id in &f[1..] {
                        self.thing(id).gone = true;
                    }
                }
                "on" => {
                    let id = self.thing(&f[1]).id;
                    self.rules
                        .entry(id)
                        .or_default()
                        .push((f[2].parse().unwrap(), raw[3..].join("\t")));
                }
                _ => panic!("{line}"),
            }
        }

        /// The clock moves on, and what was to happen by then happens, each at its time.
        fn advance(&mut self, ms: u64) {
            let to = self.clock + ms;
            while let Some(next) = (0..self.due.len())
                .filter(|&at| self.due[at].0 <= to)
                .min_by_key(|&at| self.due[at].0)
            {
                let (when, what) = self.due.remove(next);
                self.clock = when;
                self.happen(&what);
            }
            self.clock = to;
        }

        fn press(&mut self, id: u32, how: &str) -> Result<(), Failure> {
            let thing = self.thing(&id.to_string());
            if thing.gone {
                return Err(Failure(NOT_AVAILABLE.into()));
            }
            if !thing.enabled || thing.fails {
                return Err(Failure(NOT_ENABLED.into()));
            }
            self.did.push(format!("press\t{id}\t{how}"));
            for (later, what) in self.rules.get(&id).cloned().unwrap_or_default() {
                match later {
                    0 => self.happen(&what),
                    later => self.due.push((self.clock + later, what)),
                }
            }
            Ok(())
        }

        /// What is in a window to be found: the ids of what the test is true of.
        fn found(&self, window: isize, is_it: impl Fn(&Thing) -> bool) -> Vec<u32> {
            self.things
                .iter()
                .filter(|thing| thing.window == window && !thing.gone && !thing.hidden)
                .filter(|thing| is_it(thing))
                .map(|thing| thing.id)
                .collect()
        }

        fn searchable(&self, window: isize) -> Result<(), Failure> {
            if !self.is_open(window) {
                return Err(Failure(NOT_AVAILABLE.into()));
            }
            if self.hung.contains(&window) || self.broken.contains(&window) {
                return Err(Failure(TIMED_OUT.into()));
            }
            Ok(())
        }
    }

    impl Pc for Fake {
        type Button = u32;

        fn say(&mut self, line: &str) {
            self.did.push(format!("out\t{line}"));
        }

        fn now(&mut self) -> Duration {
            Duration::from_millis(self.clock)
        }

        fn wait(&mut self, time: Duration) {
            self.advance(time.as_millis() as u64);
        }

        fn windows(&mut self) -> Vec<isize> {
            self.windows
                .iter()
                .filter(|(_, pid, _)| self.pids.contains(pid))
                .map(|(hwnd, ..)| *hwnd)
                .collect()
        }

        fn title(&mut self, window: isize) -> Result<String, Unread> {
            self.reads += 1;
            if self.hung.contains(&window) {
                return Err(Unread::Hung);
            }
            self.windows
                .iter()
                .find(|(hwnd, ..)| *hwnd == window)
                .map(|(.., title)| title.clone())
                .ok_or(Unread::Gone)
        }

        fn has_hang_up(&mut self, window: isize) -> Result<bool, Failure> {
            if !self.is_open(window) {
                return Err(Failure(NOT_AVAILABLE.into()));
            }
            self.did.push(format!("search\t{window}"));
            self.searchable(window)?;
            Ok(!self
                .found(window, |thing| thing.automation_id == HANG_UP_ID)
                .is_empty())
        }

        fn buttons(&mut self, window: isize) -> Result<Vec<(String, u32)>, Failure> {
            self.searchable(window)?;
            if self.slow.contains(&window) {
                self.advance(u64::from(TRANSACTION_TIMEOUT_MS));
                return Err(Failure(TIMED_OUT.into()));
            }
            self.did.push(format!("buttons\t{window}"));
            let ids = self.found(window, |thing| {
                BUTTONS.iter().any(|(_, _, id)| *id == thing.automation_id)
            });
            Ok(ids
                .into_iter()
                .map(|id| (self.thing(&id.to_string()).automation_id.clone(), id))
                .collect())
        }

        fn read(&mut self, button: &u32) -> Result<(String, bool), Unread> {
            self.reads += 1;
            let hung = self.hung.clone();
            let thing = self.thing(&button.to_string());
            if thing.gone {
                Err(Unread::Gone)
            } else if hung.contains(&thing.window) {
                Err(Unread::Hung)
            } else {
                Ok((thing.name.clone(), thing.enabled))
            }
        }

        fn invoke(&mut self, button: &u32) -> Option<Result<(), Failure>> {
            let hung = self.hung.clone();
            let thing = self.thing(&button.to_string());
            if hung.contains(&thing.window) {
                return Some(Err(Failure(TIMED_OUT.into())));
            }
            (!thing.gone && thing.invoke).then(|| self.press(*button, "invoke"))
        }

        fn toggle(&mut self, button: &u32) -> Result<(), Failure> {
            let thing = self.thing(&button.to_string());
            if thing.gone || !thing.toggle {
                return Err(Failure(NO_PATTERN.into()));
            }
            self.press(*button, "toggle")
        }

        fn choices(&mut self, window: isize) -> Result<Vec<(String, u32)>, Failure> {
            self.searchable(window)?;
            let mut choices = self.found(window, |thing| thing.kind == "button");
            choices.extend(self.found(window, |thing| thing.kind == "menuitem"));
            Ok(choices
                .into_iter()
                .map(|id| (self.thing(&id.to_string()).name.clone(), id))
                .collect())
        }

        fn megabytes(&mut self) -> u64 {
            self.megabytes
        }
    }

    // ---------- playing what the harness played ----------

    /// The bridge on a made-up PC, driven by the steps of the golden file.
    #[derive(Default)]
    struct Play {
        pc: Fake,
        bridge: Option<Bridge<u32>>,
        /// The lines that came from the helper since the last pass.
        lines: VecDeque<String>,
        eof: bool,
        ended: bool,
    }

    impl Play {
        /// One step, and what the bridge then did.
        fn step(&mut self, step: &str) -> Vec<String> {
            let parts: Vec<&str> = step.split('\t').collect();
            match parts[0] {
                "begin" => self.bridge = Some(Bridge::start(&mut self.pc)),
                // As in run(): the lines that came, the meeting as it is then, and the wait for the next pass. The
                // end of stdin ends it, after the lines that came before it.
                "pass" => {
                    assert!(!self.ended, "a pass after the end");
                    let bridge = self.bridge.as_mut().unwrap();
                    while let Some(line) = self.lines.pop_front() {
                        bridge.line(&mut self.pc, &line);
                    }
                    if self.eof {
                        self.pc.did.push("exit".into());
                        self.ended = true;
                    } else {
                        bridge.pass(&mut self.pc);
                        self.pc.advance(PASS_EVERY.as_millis() as u64);
                    }
                }
                "line" => self.lines.push_back(field(parts.get(1).unwrap_or(&""))),
                "eof" => self.eof = true,
                "tick" => self.pc.advance(parts[1].parse().unwrap()),
                _ => self.pc.happen(step),
            }
            std::mem::take(&mut self.pc.did)
        }

        fn steps(&mut self, steps: &[&str]) -> Vec<String> {
            steps.iter().flat_map(|step| self.step(step)).collect()
        }
    }

    fn is_result(line: &str) -> bool {
        ["out", "search", "buttons", "press", "exit"]
            .iter()
            .any(|kind| {
                line.strip_prefix(kind)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('\t'))
            })
    }

    /// A step of a session of the golden file, and what the script did after it.
    type Step = (&'static str, Vec<String>);

    /// The sessions of the golden file: the name of each, and its steps.
    fn sessions() -> Vec<(&'static str, Vec<Step>)> {
        let mut sessions: Vec<(&str, Vec<Step>)> = Vec::new();
        for line in GOLDEN
            .lines()
            .skip_while(|line| !line.starts_with("session\t"))
        {
            if let Some(name) = line.strip_prefix("session\t") {
                sessions.push((name, Vec::new()));
                continue;
            }
            let steps = &mut sessions.last_mut().unwrap().1;
            if is_result(line) {
                let (kind, rest) = line.split_once('\t').unwrap_or((line, ""));
                let result = match kind {
                    "out" => format!("out\t{}", without_powershell(&field(rest))),
                    _ => line.to_string(),
                };
                steps.last_mut().unwrap().1.push(result);
            } else {
                steps.push((line, Vec::new()));
            }
        }
        sessions
    }

    /// A line of the script's without what PowerShell puts around the words for a failed call:
    /// `Exception calling "Invoke" with "0" argument(s): "..."`.
    fn without_powershell(line: &str) -> String {
        const BEFORE: &str = r#"Exception calling \""#;
        const WORDS: &str = r#"argument(s): \""#;
        let Some(at) = line.find(BEFORE) else {
            return line.to_string();
        };
        let words = line[at..].find(WORDS).unwrap() + at + WORDS.len();
        let said = line[words..].strip_suffix(r#"\""}"#).unwrap();
        format!("{}{said}\"}}", &line[..at])
    }

    /// What the bridge does in a session of the golden file: the steps in which something happens to the meeting or
    /// comes from the helper, each followed by what the bridge did.
    fn played(name: &str) -> Vec<String> {
        let sessions = sessions();
        let (_, steps) = sessions
            .iter()
            .find(|(session, _)| *session == name)
            .unwrap_or_else(|| panic!("no session {name}"));
        let mut play = Play::default();
        let mut all = Vec::new();
        let mut begun = false;
        for (step, _) in steps {
            let did = play.step(step);
            if begun {
                let quiet = ["element", "on"].iter().any(|kind| step.starts_with(kind));
                all.extend((!quiet).then(|| step.to_string()));
                all.extend(did);
            }
            begun |= *step == "begin";
        }
        all
    }

    const TITLE: &str = "Weekly sync | Microsoft Teams";
    const MIC: &str = "Mute mic (Ctrl+Shift+M)";
    const CAM: &str = "Turn camera on (Ctrl+Shift+O)";
    const HAND: &str = "Raise";
    const SHARE: &str = "Share (Ctrl+Shift+E)";
    const CHAT: &str = "Chat";

    /// The names of the seven buttons, in the order of Key, all enabled.
    fn seen(mic: &str, cam: &str, hand: &str, share: &str, chat: &str) -> Seen {
        [mic, cam, hand, "React", chat, share, "Leave (Ctrl+Shift+H)"]
            .map(|name| (name.to_string(), true))
    }

    /// What the bridge says of the meeting of the harness's template.
    fn usual() -> String {
        format!(
            "out\t{}",
            meeting_line(TITLE, &seen(MIC, CAM, HAND, SHARE, CHAT))
        )
    }

    /// The template's meeting on the made-up PC, with these names.
    fn meeting(title: &str, mic: &str, cam: &str, hand: &str, share: &str, chat: &str) -> Play {
        let mut play = Play::default();
        for line in golden("template") {
            let line = line
                .join("\t")
                .replace("{title}", title)
                .replace("{mic}", mic)
                .replace("{cam}", cam)
                .replace("{hand}", hand)
                .replace("{share}", share)
                .replace("{chat}", chat);
            // The fields are read once more by the PC: what is written with a \ stays as it is that way.
            play.pc.happen(&line.replace('\\', "\\\\"));
        }
        play
    }

    fn usual_meeting() -> Play {
        let mut play = meeting(TITLE, MIC, CAM, HAND, SHARE, CHAT);
        play.step("begin");
        play
    }

    // ---------- the script's own answers ----------

    #[test]
    fn every_session_goes_as_with_the_script() {
        let mut compared = 0;
        for (name, steps) in sessions() {
            if NOT_AS_THE_SCRIPT.contains(&name) {
                continue;
            }
            let mut play = Play::default();
            for (at, (step, theirs)) in steps.iter().enumerate() {
                let ours = play.step(step);
                assert_eq!(&ours, theirs, "{name}, step {at}: {step}");
            }
            compared += 1;
        }
        assert_eq!(compared, 25);
        for name in NOT_AS_THE_SCRIPT {
            assert!(
                sessions().iter().any(|(session, _)| *session == name),
                "{name}"
            );
        }
    }

    #[test]
    fn a_meeting_is_said_as_the_script_says_it() {
        let (mut said, mut with_ampersand) = (0, 0);
        for part in golden("state") {
            let [title, mic, cam, hand, share, chat, line] = &part[..] else {
                panic!("{part:?}");
            };
            let ours = meeting_line(title, &seen(mic, cam, hand, share, chat));
            if title.contains('&') {
                // The script is handed the window's title without its first "&", and says that one. Here the title
                // is said as it is: a_title_is_said_with_its_ampersands.
                let without = title.replacen('&', "", 1);
                assert_eq!(
                    &meeting_line(&without, &seen(mic, cam, hand, share, chat)),
                    line,
                    "{part:?}"
                );
                assert_ne!(&ours, line, "{part:?}");
                with_ampersand += 1;
            } else {
                assert_eq!(&ours, line, "{part:?}");
            }
            said += 1;
        }
        assert!(said > 140, "{said}");
        assert_eq!(with_ampersand, 5);
    }

    #[test]
    fn the_same_buttons_are_reactions_as_for_the_script() {
        // The script's comparison of whole names takes no notice of characters that do not show.
        let not_as_the_script = [("like", "Li\u{ad}ke"), ("like", "Like\0")];
        let (mut asked, mut pressed) = (0, 0);
        for part in golden("reaction") {
            let [word, kind, name, theirs] = &part[..] else {
                panic!("{part:?}");
            };
            let mut play = usual_meeting();
            let did = play.steps(&[
                &format!(
                    "element\t21\t501\t{kind}\t-\tei\t{}",
                    name.replace('\\', "\\\\")
                ),
                "pass",
                &format!("line\treact {word}"),
                "pass",
            ]);
            let ours = did.iter().any(|did| did == "press\t21\tinvoke");
            let theirs = theirs == "1";
            if not_as_the_script.contains(&(word.as_str(), name.as_str())) {
                assert!(theirs && !ours, "{part:?}");
            } else {
                assert_eq!(ours, theirs, "{part:?}");
            }
            asked += 1;
            pressed += usize::from(ours);
        }
        assert!(asked > 150 && pressed > 40, "{asked} {pressed}");
    }

    #[test]
    fn a_text_is_written_as_the_script_writes_it() {
        let mut written = 0;
        for part in golden("log") {
            let [text, line] = &part[..] else {
                panic!("{part:?}");
            };
            assert_eq!(&log_line(text), line, "{part:?}");
            written += 1;
        }
        assert!(written > 10, "{written}");
    }

    #[test]
    fn every_character_is_written_as_the_script_writes_it() {
        let mut characters = 0;
        for part in golden("every") {
            let [first, last, hash] = &part[..] else {
                panic!("{part:?}");
            };
            let code = |text: &str| u32::from_str_radix(text, 16).unwrap();
            let text: String = (code(first)..=code(last))
                .map(|c| char::from_u32(c).unwrap())
                .collect();
            // FNV-1a over the line as UTF-8.
            let ours = log_line(&text)
                .bytes()
                .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
                });
            assert_eq!(&format!("{ours:016x}"), hash, "{first}-{last}");
            characters += text.chars().count();
        }
        assert_eq!(characters, 0x10000 - 0x800);
    }

    // ---------- where it does better than the script ----------

    const NOT_IN_A_MEETING: &str = "out\t{\"type\":\"meeting\",\"inMeeting\":false}";

    /// What the bridge says of a meeting: its window's title, the five names that are said, and which of the seven
    /// buttons, in the order of Key, can be pressed.
    fn said(title: &str, [mic, cam, hand, share, chat]: [&str; 5], can: [bool; 7]) -> String {
        let mut seen = seen(mic, cam, hand, share, chat);
        for (seen, can) in seen.iter_mut().zip(can) {
            seen.1 = can;
        }
        format!("out\t{}", meeting_line(title, &seen))
    }

    #[test]
    fn a_meeting_window_that_closes_is_noticed_with_the_next_pass() {
        // The script says a meeting without a title and without buttons first, and "no meeting" three passes later.
        assert_eq!(
            played("the-meeting-window-closes"),
            [
                "pass",
                "search\t501",
                "buttons\t501",
                &usual(),
                "pass",
                "close\t501",
                "pass",
                NOT_IN_A_MEETING,
                "pass",
                "pass",
                "pass",
                "pass",
            ]
        );
    }

    #[test]
    fn when_the_meeting_window_closes_another_meeting_is_found_in_the_same_pass() {
        let other = said(
            "Other call | Microsoft Teams",
            ["Unmute", "", "", "", ""],
            [true, false, false, false, false, false, true],
        );
        assert_eq!(
            played("one-of-two-meetings-closes"),
            [
                "pass",
                "search\t501",
                "buttons\t501",
                &usual(),
                "pass",
                "close\t501",
                "pass",
                "search\t502",
                "buttons\t502",
                &other,
                "pass",
                "pass",
                "pass",
                "pass",
                "pass",
                "search\t502",
            ]
        );
    }

    #[test]
    fn buttons_that_teams_made_anew_are_found_with_the_next_pass() {
        // The script says empty names and that nothing can be pressed, until a press of one of them has failed.
        let anew = said(
            TITLE,
            [
                "Unmute mic (Ctrl+Shift+M)",
                "Turn camera off (Ctrl+Shift+O)",
                HAND,
                SHARE,
                CHAT,
            ],
            [true; 7],
        );
        assert_eq!(
            played("the-buttons-are-made-anew"),
            [
                "pass",
                "search\t501",
                "buttons\t501",
                &usual(),
                "pass",
                "gone\t11\t12\t13\t14\t15\t16\t17",
                "pass",
                "buttons\t501",
                &anew,
                "pass",
                "pass",
                "pass",
                "search\t501",
                "pass",
                "pass",
                "line\tmute",
                "pass",
                "press\t115\ttoggle",
                "search\t501",
                "line\tmute",
                "pass",
                "press\t115\ttoggle",
                "search\t501",
                "pass",
            ]
        );
    }

    #[test]
    fn a_button_that_is_gone_for_good_is_not_held_on_to() {
        let without_hand = said(
            TITLE,
            [MIC, CAM, "", SHARE, CHAT],
            [true, true, false, true, true, true, true],
        );
        assert_eq!(
            played("one-button-is-gone"),
            [
                "pass",
                "search\t501",
                "buttons\t501",
                &usual(),
                "gone\t12",
                "pass",
                "buttons\t501",
                &without_hand,
                "pass",
                "pass",
                "pass",
                "pass",
                "search\t501",
                "pass",
                "line\thand",
                "pass",
                // It is looked for once more when it is asked for. The script tries to press the one it holds.
                "buttons\t501",
                "out\t{\"type\":\"log\",\"msg\":\"no \\u0027hand\\u0027 button in the meeting window\"}",
                "search\t501",
                "pass",
            ]
        );
    }

    #[test]
    fn when_the_meeting_ends_in_its_window_the_buttons_are_looked_for_once_more() {
        // The window stays, without the buttons. It says what the script says, when the script says it: a meeting
        // without buttons until the next look at the windows. A window that is searched for its hang-up button too
        // early is not searched again for 30 seconds, so that is left to the look, as in the script.
        let again = said(
            TITLE,
            [MIC, "", "", "", ""],
            [true, false, false, false, false, false, true],
        );
        assert_eq!(
            played("the-meeting-ends-in-its-window"),
            [
                "pass",
                "search\t501",
                "buttons\t501",
                &usual(),
                "pass",
                "gone\t11\t12\t13\t14\t15\t16\t17",
                "pass",
                "buttons\t501",
                &said(TITLE, [""; 5], [false; 7]),
                "pass",
                "pass",
                "pass",
                "search\t501",
                NOT_IN_A_MEETING,
                "pass",
                "pass",
                "pass",
                "tick\t30000",
                "pass",
                "search\t501",
                "buttons\t501",
                &again,
                "pass",
            ]
        );
    }

    #[test]
    fn a_name_that_changes_only_the_case_of_its_letters_is_said() {
        // The script compares with the last line it said the way PowerShell compares texts, and says none of the
        // first three.
        const LOUD: &str = "MUTE MIC (CTRL+SHIFT+M)";
        const LOUD_TITLE: &str = "WEEKLY SYNC | Microsoft Teams";
        let with = |title, mic| said(title, [mic, CAM, HAND, SHARE, CHAT], [true; 7]);
        assert_eq!(
            played("a-name-changes-only-the-case-of-its-letters"),
            [
                "pass",
                "search\t501",
                "buttons\t501",
                &usual(),
                "name\t15\tMUTE MIC (CTRL+SHIFT+M)",
                "pass",
                &with(TITLE, LOUD),
                "title\t501\tWEEKLY SYNC | Microsoft Teams",
                "pass",
                &with(LOUD_TITLE, LOUD),
                "name\t15\tMute mic (Ctrl+Shift+M)",
                "pass",
                &with(LOUD_TITLE, MIC),
                "name\t15\tUnmute mic (Ctrl+Shift+M)",
                "pass",
                &with(LOUD_TITLE, "Unmute mic (Ctrl+Shift+M)"),
            ]
        );
    }

    #[test]
    fn a_title_is_said_with_its_ampersands() {
        // .NET's UI Automation hands the script a window's title without the first "&" in it: to the script these
        // meetings are "QA session", "RD & Sales", "A & B" and "Start".
        for (title, said) in [
            ("Q&A session | Microsoft Teams", "Q\\u0026A session"),
            ("R&D & Sales | Microsoft Teams", "R\\u0026D \\u0026 Sales"),
            ("A && B | Microsoft Teams", "A \\u0026\\u0026 B"),
            ("&Start | Microsoft Teams", "\\u0026Start"),
        ] {
            let mut play = meeting(title, MIC, CAM, HAND, SHARE, CHAT);
            play.step("begin");
            let line = &play.step("pass")[2];
            assert!(
                line.contains(&format!("\"title\":\"{said}\",")),
                "{title}: {line}"
            );
        }
    }

    #[test]
    fn a_word_with_a_letter_that_does_not_show_is_another_word() {
        // To the script these are "mute", "video" and twice "react like": it presses them all.
        assert_eq!(
            played("words-with-letters-that-do-not-show"),
            [
                "pass",
                "search\t501",
                "buttons\t501",
                &usual(),
                "line\t\\ufeffmute",
                "pass",
                "search\t501",
                "line\tvi\\u00addeo",
                "pass",
                "search\t501",
                "line\treact li\\u00adke",
                "pass",
                "search\t501",
                "line\tREACT\\u00ad LIKE\\ufeff",
                "pass",
                "search\t501",
                "pass",
            ]
        );
    }

    #[test]
    fn a_window_that_can_not_be_searched_is_passed_over() {
        // In the script the failed search ends the look: no meeting, whatever the other windows hold.
        let mut play = meeting(TITLE, MIC, CAM, HAND, SHARE, CHAT);
        play.steps(&["window\t401\t100\tChat | Microsoft Teams", "front\t401"]);
        play.pc.broken.push(401);
        play.step("begin");
        assert_eq!(
            play.step("pass"),
            ["search\t401", "search\t501", "buttons\t501", &usual()]
        );
        // It is searched again with every look, not 30 seconds later: it was not found to be without a meeting.
        assert!(play.steps(&["pass"; 4]).is_empty());
        assert_eq!(play.step("pass"), ["search\t401", "search\t501"]);
    }

    #[test]
    fn a_meeting_window_that_does_not_answer_in_time_is_kept_and_nothing_is_said_of_it() {
        // The script waits in its call for as long as Teams hangs.
        let mut play = usual_meeting();
        play.step("pass");
        play.pc.hung.push(501);
        play.pc.reads = 0;
        assert!(play.steps(&["pass"; 8]).is_empty());
        // With every pass its title was asked for, and then none of its seven buttons. One of these passes looked
        // through the windows, which asks for the title too, and searched nothing.
        assert_eq!(play.pc.reads, 9);
        // A press says that it failed, and then that the buttons could not be looked for again.
        play.step("line\tvideo");
        let timed_out = |what: &str| {
            format!("out\t{{\"type\":\"log\",\"msg\":\"{what}: The operation has timed out.\"}}")
        };
        assert_eq!(
            play.step("pass"),
            [
                timed_out("couldn\\u0027t press \\u0027video\\u0027"),
                timed_out("command \\u0027video\\u0027 failed"),
            ]
        );
        // When it answers again it is read as before: it is not searched, and its buttons are the ones it had.
        play.step("name\t15\tUnmute mic (Ctrl+Shift+M)");
        play.pc.hung.clear();
        assert_eq!(
            play.step("pass"),
            [said(
                TITLE,
                ["Unmute mic (Ctrl+Shift+M)", CAM, HAND, SHARE, CHAT],
                [true; 7]
            )]
        );
        play.step("line\tvideo");
        assert_eq!(play.step("pass")[0], "press\t14\tinvoke");
    }

    #[test]
    fn a_window_without_a_meeting_that_does_not_answer_is_asked_again_with_every_look() {
        let mut play = Play::default();
        play.steps(&["procs\t100", "window\t401\t100\tChat | Microsoft Teams"]);
        play.pc.hung.push(401);
        play.step("begin");
        assert_eq!(play.step("pass"), [NOT_IN_A_MEETING]);
        assert!(play.steps(&["pass"; 3]).is_empty());
        assert_eq!(play.pc.reads, 4);
        play.pc.hung.clear();
        assert_eq!(play.step("pass"), ["search\t401"]);
    }

    #[test]
    fn a_meeting_window_that_can_not_be_searched_is_kept() {
        // In the script the failed search ends the meeting for that pass.
        let mut play = usual_meeting();
        play.step("pass");
        play.pc.broken.push(501);
        assert_eq!(play.steps(&["pass"; 5]), ["search\t501"]);
        play.pc.broken.clear();
        assert_eq!(play.steps(&["pass"; 5]), ["search\t501"]);
    }

    #[test]
    fn a_new_meeting_window_whose_buttons_are_not_found_in_time_is_searched_again_two_seconds_later(
    ) {
        // It has a hang-up button, but the search for its seven buttons gets no answer in the ten seconds it has.
        let mut play = meeting(TITLE, MIC, CAM, HAND, SHARE, CHAT);
        play.pc.slow.push(501);
        play.step("begin");
        assert_eq!(play.step("pass"), ["search\t501", NOT_IN_A_MEETING]);
        // Without a meeting the windows are looked through with every pass: not so after this. Five passes are the
        // two seconds, which count from when the search gave up.
        assert_eq!(passes_with_a_search(&mut play, 15), [4, 9, 14]);
        // A line from the helper makes the next pass look, as always.
        play.step("line\tnot a command");
        assert_eq!(play.step("pass"), ["search\t501"]);
        // When it answers it is the meeting, with the next look.
        play.pc.slow.clear();
        assert!(play.steps(&["pass"; 4]).is_empty());
        assert_eq!(play.step("pass"), ["search\t501", "buttons\t501", &usual()]);
    }

    #[test]
    fn one_button_that_does_not_answer_in_time_ends_the_reading_of_that_pass() {
        let mut play = usual_meeting();
        play.step("pass");
        // The window answers, its buttons do not: the mute button is the first that is asked.
        play.pc.hung.push(501);
        play.pc.reads = 0;
        let bridge = play.bridge.as_ref().unwrap();
        assert_eq!(bridge.glance(&mut play.pc), Err(Unread::Hung));
        assert_eq!(play.pc.reads, 1);
        play.pc.hung.clear();
        assert_eq!(
            bridge.glance(&mut play.pc),
            Ok(seen(MIC, CAM, HAND, SHARE, CHAT))
        );
        assert_eq!(play.pc.reads, 8);
    }

    // ---------- when it looks ----------

    /// The passes, of so many, in which a window was searched.
    fn passes_with_a_search(play: &mut Play, passes: usize) -> Vec<usize> {
        (0..passes)
            .filter(|_| {
                play.step("pass")
                    .iter()
                    .any(|did| did.starts_with("search\t"))
            })
            .collect()
    }

    #[test]
    fn in_a_meeting_the_windows_are_looked_through_every_two_seconds() {
        let mut play = usual_meeting();
        assert_eq!(passes_with_a_search(&mut play, 16), [0, 5, 10, 15]);
    }

    #[test]
    fn a_line_makes_the_next_pass_look_through_the_windows() {
        let mut play = usual_meeting();
        play.step("pass");
        assert!(play.step("pass").is_empty());
        play.step("line\tnot a command");
        assert_eq!(play.step("pass"), ["search\t501"]);
        // And the two seconds count from there.
        assert_eq!(passes_with_a_search(&mut play, 6), [4]);
    }

    #[test]
    fn a_window_without_a_meeting_is_searched_when_it_is_new_renamed_or_thirty_seconds_later() {
        let mut play = Play::default();
        play.steps(&[
            "procs\t100",
            "window\t401\t100\tChat | Microsoft Teams",
            "begin",
        ]);
        // 75 passes are 30 seconds.
        assert_eq!(passes_with_a_search(&mut play, 160), [0, 75, 150]);
        play.step("title\t401\tCalendar | Microsoft Teams");
        assert_eq!(play.step("pass"), ["search\t401"]);
        play.step("title\t401\tCALENDAR | MICROSOFT TEAMS");
        assert!(play.step("pass").is_empty());
        play.step("window\t402\t100\tSettings");
        assert_eq!(play.step("pass"), ["search\t402"]);
        assert!(play.step("pass").is_empty());
    }

    #[test]
    fn windows_that_are_gone_are_forgotten() {
        let mut play = Play::default();
        play.steps(&["procs\t100", "begin"]);
        for window in 1..=40 {
            play.steps(&[
                &format!("window\t{window}\t100\tA call that was declined"),
                "pass",
                &format!("close\t{window}"),
            ]);
        }
        // The script's list keeps them for good.
        assert_eq!(play.bridge.as_ref().unwrap().searched.len(), 40);
        play.steps(&["tick\t30000", "pass"]);
        assert!(play.bridge.as_ref().unwrap().searched.is_empty());
    }

    /// Whether "react like" presses a reaction that is in the menu for one millisecond only, so long after the menu
    /// was asked for.
    fn a_reaction_is_pressed_that_comes_after(ms: u64) -> bool {
        let mut play = usual_meeting();
        let did = play.steps(&[
            "element\t21\t501\tbutton\t-\teih\tLike",
            &format!("on\t13\t{ms}\tshown\t1\t21"),
            &format!("on\t13\t{}\tshown\t0\t21", ms + 1),
            "pass",
            "line\treact like",
            "pass",
        ]);
        did.iter().any(|did| did == "press\t21\tinvoke")
    }

    #[test]
    fn the_reactions_menu_is_looked_at_every_150_ms_for_two_and_a_half_seconds() {
        // As the script does: it sleeps 150 ms before every look, and goes on while less than 2500 ms have passed.
        // So the last of its looks is after 2550 ms.
        let looks: Vec<u64> = (1..=3000)
            .filter(|&ms| a_reaction_is_pressed_that_comes_after(ms))
            .collect();
        let every_150_ms: Vec<u64> = (1..=17).map(|look| look * 150).collect();
        assert_eq!(looks, every_150_ms);
    }

    // ---------- its own weight ----------

    fn recycling(megabytes: u64) -> String {
        format!("out\t{{\"type\":\"log\",\"msg\":\"recycling at {megabytes} MB\"}}")
    }

    #[test]
    fn without_a_meeting_it_ends_itself_above_a_hundred_megabytes() {
        let mut play = Play::default();
        play.step("begin");
        let bridge = play.bridge.as_mut().unwrap();
        // It is weighed every 30 seconds, and not before.
        play.pc.megabytes = 5000;
        assert!(!bridge.too_heavy(&mut play.pc));
        play.pc.advance(29_999);
        assert!(!bridge.too_heavy(&mut play.pc));
        play.pc.megabytes = 100;
        play.pc.advance(1);
        assert!(!bridge.too_heavy(&mut play.pc));
        play.pc.megabytes = 101;
        assert!(!bridge.too_heavy(&mut play.pc));
        play.pc.advance(30_000);
        assert!(play.pc.did.is_empty());
        assert!(bridge.too_heavy(&mut play.pc));
        assert_eq!(play.pc.did, [recycling(101)]);
    }

    #[test]
    fn in_a_meeting_it_ends_itself_above_three_hundred_megabytes() {
        let mut play = usual_meeting();
        play.step("pass");
        let bridge = play.bridge.as_mut().unwrap();
        play.pc.megabytes = 300;
        play.pc.advance(30_000);
        assert!(!bridge.too_heavy(&mut play.pc));
        play.pc.megabytes = 301;
        play.pc.advance(30_000);
        assert!(bridge.too_heavy(&mut play.pc));
        assert_eq!(play.pc.did, [recycling(301)]);
    }

    // ---------- the parts ----------

    #[test]
    fn the_name_of_the_meeting_is_the_title_without_teams_name() {
        for (title, name) in [
            ("Weekly sync | Microsoft Teams", "Weekly sync"),
            ("Weekly sync|microsoft teams  ", "Weekly sync"),
            ("A | B | Microsoft Teams", "A | B"),
            (
                "A | Microsoft Teams | Microsoft Teams",
                "A | Microsoft Teams",
            ),
            ("| Microsoft Teams", ""),
            ("Microsoft Teams", "Microsoft Teams"),
            ("A - Microsoft Teams", "A - Microsoft Teams"),
            ("A | Microsoft Teams (2)", "A | Microsoft Teams (2)"),
            ("Teams", "Teams"),
            ("", ""),
        ] {
            assert_eq!(meeting_title(title), name, "{title:?}");
        }
    }

    #[test]
    fn only_the_windows_of_teams_are_looked_at() {
        // Two processes of Teams, two of other programs, and windows of processes that are gone or unknown.
        let running = |pid| {
            let name = match pid {
                100 | 300 => "ms-teams",
                200 => "msedge",
                400 => "ms-teams-updater",
                _ => return None,
            };
            Some(name.to_string())
        };
        let windows = [
            (1, 200),
            (2, 100),
            (3, 400),
            (4, 300),
            (5, 100),
            (6, 500),
            (7, 0),
        ];
        // The windows of every process of Teams, in the order they came.
        assert_eq!(teams_windows(windows, "ms-teams", running), [2, 4, 5]);
        // Upper and lower case are alike, as for the script's Get-Process.
        assert_eq!(teams_windows(windows, "MS-Teams", running), [2, 4, 5]);
        assert_eq!(teams_windows(windows, "msedge", running), [1]);
        // Without a process of Teams there is none: whatever the windows of the others hold.
        assert!(teams_windows(windows, "teams", running).is_empty());
        assert!(teams_windows([(1, 200), (3, 400), (6, 500)], "ms-teams", running).is_empty());
        assert!(teams_windows([], "ms-teams", running).is_empty());
    }

    #[test]
    fn a_process_is_asked_for_its_name_once_with_every_list_of_the_windows() {
        let windows = [(1, 100), (2, 100), (3, 200), (4, 100)];
        let mut asked = Vec::new();
        let teams = teams_windows(windows, "ms-teams", |pid| {
            asked.push(pid);
            Some("ms-teams".to_string())
        });
        assert_eq!(teams, [1, 2, 3, 4]);
        assert_eq!(asked, [100, 200]);
        // A Teams that ended can leave its id to another program: what the id was called at the last look does not
        // count.
        let other = |pid| Some(if pid == 100 { "notepad" } else { "ms-teams" }.to_string());
        assert_eq!(teams_windows(windows, "ms-teams", other), [3]);
    }

    #[test]
    fn the_length_of_its_name_counts_for_every_kind_of_reaction_button() {
        assert!(is_reaction("Like", "Like"));
        assert!(is_reaction("like reaction, 3 people", "Like"));
        assert!(is_reaction("Send a like", "Like"));
        assert!(!is_reaction("Like it", "Like"));
        // 29 characters are few enough, 30 are not: also for a name that begins as it should.
        assert!(is_reaction("Like reaction, 10 people here", "Like"));
        assert!(!is_reaction("Like reaction, 100 people here", "Like"));
        assert!(!is_reaction("This button has a long name: Like", "Like"));
    }

    #[test]
    fn powershells_words_around_a_failure_are_taken_off() {
        assert_eq!(
            without_powershell(
                r#"{"type":"log","msg":"couldn\u0027t press \u0027mute\u0027: Exception calling \"Toggle\" with \"0\" argument(s): \"Unsupported Pattern.\""}"#
            ),
            r#"{"type":"log","msg":"couldn\u0027t press \u0027mute\u0027: Unsupported Pattern."}"#
        );
        assert_eq!(without_powershell(NOT_IN_MEETING), NOT_IN_MEETING);
    }

    // ---------- on this PC ----------

    #[test]
    #[ignore = "asks UI Automation for the windows of this PC"]
    fn teams_live_the_windows_are_the_ones_that_ui_automation_lists() {
        // SAFETY: plain calls, on the one thread that uses these objects.
        let theirs = || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
            let all = uia
                .GetRootElement()
                .unwrap()
                .FindAll(
                    windows::Win32::UI::Accessibility::TreeScope_Children,
                    &uia.CreateTrueCondition().unwrap(),
                )
                .unwrap();
            (0..all.Length().unwrap())
                .filter_map(|at| all.GetElement(at).ok()?.CurrentNativeWindowHandle().ok())
                .map(|window| window.0 as isize)
                .collect::<Vec<isize>>()
        };
        // A window can come or go between the two lists: then they are made again.
        let mut lists = (Vec::new(), Vec::new());
        for _ in 0..5 {
            lists = (desktop_windows(), theirs());
            if lists.0 == lists.1 {
                break;
            }
        }
        assert!(!lists.0.is_empty());
        assert_eq!(lists.0, lists.1);
    }

    /// This PC, but of the windows of Teams only those of the programs that the test started: Edge can have others.
    /// What is said is kept. With a `clock` the time is the one it shows, and waiting only moves it on.
    struct Ours {
        pc: WindowsPc,
        pids: Vec<u32>,
        said: Vec<String>,
        clock: Option<Duration>,
    }

    impl Pc for Ours {
        type Button = IUIAutomationElement;

        fn say(&mut self, line: &str) {
            self.said.push(line.into());
        }
        fn now(&mut self) -> Duration {
            self.clock.unwrap_or_else(|| self.pc.now())
        }
        fn wait(&mut self, time: Duration) {
            match &mut self.clock {
                Some(clock) => *clock += time,
                None => self.pc.wait(time),
            }
        }
        fn windows(&mut self) -> Vec<isize> {
            let mut windows = self.pc.windows();
            windows.retain(|&window| self.pids.contains(&process_id(window)));
            windows
        }
        fn title(&mut self, window: isize) -> Result<String, Unread> {
            self.pc.title(window)
        }
        fn has_hang_up(&mut self, window: isize) -> Result<bool, Failure> {
            self.pc.has_hang_up(window)
        }
        fn buttons(&mut self, window: isize) -> Result<Vec<(String, Self::Button)>, Failure> {
            self.pc.buttons(window)
        }
        fn read(&mut self, button: &Self::Button) -> Result<(String, bool), Unread> {
            self.pc.read(button)
        }
        fn invoke(&mut self, button: &Self::Button) -> Option<Result<(), Failure>> {
            self.pc.invoke(button)
        }
        fn toggle(&mut self, button: &Self::Button) -> Result<(), Failure> {
            self.pc.toggle(button)
        }
        fn choices(&mut self, window: isize) -> Result<Vec<(String, Self::Button)>, Failure> {
            self.pc.choices(window)
        }
        fn megabytes(&mut self) -> u64 {
            self.pc.megabytes()
        }
    }

    /// Passes until the bridge says a line with all of `parts` in it, and hands that line back.
    fn until_said(
        bridge: &mut Bridge<IUIAutomationElement>,
        pc: &mut Ours,
        parts: &[&str],
    ) -> String {
        let from = Instant::now();
        loop {
            bridge.pass(pc);
            if let Some(line) = pc
                .said
                .iter()
                .find(|line| parts.iter().all(|part| line.contains(part)))
            {
                let line = line.clone();
                pc.said.clear();
                return line;
            }
            assert!(
                from.elapsed() < Duration::from_secs(60),
                "{parts:?} was not said, but {:?}",
                pc.said
            );
            thread::sleep(PASS_EVERY);
        }
    }

    /// A program that a test started. It is ended when the test is over, also a test that fails, and the profile that
    /// Edge had is deleted.
    struct Started {
        program: std::process::Child,
        profile: Option<std::path::PathBuf>,
    }

    impl Drop for Started {
        fn drop(&mut self) {
            // It can have ended already.
            let _ = self.program.kill();
            let _ = self.program.wait();
            let Some(profile) = &self.profile else {
                return;
            };
            // Edge's other processes let go of the profile a moment later.
            for _ in 0..50 {
                if std::fs::remove_dir_all(profile).is_ok() || !profile.exists() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }

    /// A stand-in for a meeting, and the PC that sees only its windows. Teams shows its meeting with the same engine as
    /// Edge, so a page in Edge with buttons of Teams' ids and names looks the same to UI Automation. It gets a profile
    /// of its own.
    fn stand_in() -> (Started, Ours) {
        let edge = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ]
        .into_iter()
        .find(|path| std::path::Path::new(path).is_file())
        .expect("Microsoft Edge");
        let page =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/teams-stand-in.html");
        let profile =
            std::env::temp_dir().join(format!("edge-native-teams-stand-in-{}", std::process::id()));
        let program = std::process::Command::new(edge)
            .arg(format!(
                "--app=file:///{}",
                page.to_str().unwrap().replace('\\', "/")
            ))
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--window-size=900,300",
            ])
            // Without this Edge only begins to tell UI Automation about the page when it is first asked, and that
            // first search finds nothing.
            .arg("--force-renderer-accessibility")
            .spawn()
            .unwrap();
        let browser = Started {
            program,
            profile: Some(profile),
        };

        // SAFETY: a plain call.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let pc = Ours {
            pc: WindowsPc::new("msedge".into()).unwrap(),
            pids: vec![browser.program.id()],
            said: Vec::new(),
            clock: None,
        };
        (browser, pc)
    }

    const LOOK_ALIKE: &str = "Look-alike meeting | Microsoft Teams";

    /// A window of another program, PowerShell, that looks like a meeting to UI Automation and is in front of all
    /// others: testdata/teams-look-alike.ps1. Its title is LOOK_ALIKE until one of its buttons is pressed or a key
    /// comes to it. The PC sees it like the stand-in's from here on, as far as it is Teams'.
    fn look_alike(pc: &mut Ours) -> (Started, isize) {
        use std::os::windows::process::CommandExt;

        let script =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/teams-look-alike.ps1");
        let program = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(script)
            // CREATE_NO_WINDOW: it comes without a console.
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap();
        let program = Started {
            program,
            profile: None,
        };
        pc.pids.push(program.program.id());
        let from = Instant::now();
        loop {
            let window = desktop_windows().into_iter().find(|&window| {
                process_id(window) == program.program.id()
                    && pc.pc.title(window).as_deref() == Ok(LOOK_ALIKE)
            });
            if let Some(window) = window {
                return (program, window);
            }
            assert!(
                from.elapsed() < Duration::from_secs(60),
                "the look-alike did not come"
            );
            thread::sleep(Duration::from_millis(200));
        }
    }

    #[test]
    #[ignore = "opens a stand-in for a meeting in Microsoft Edge and a look-alike of it in PowerShell, and presses the stand-in's buttons. Keep off the keyboard and the mouse meanwhile"]
    fn teams_live_a_stand_in_meeting_is_read_and_its_buttons_are_pressed() {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        // SAFETY: a plain call.
        let in_front = || unsafe { GetForegroundWindow() }.0 as isize;

        let (_browser, mut pc) = stand_in();
        let mut bridge = Bridge::start(&mut pc);
        let found = until_said(&mut bridge, &mut pc, &["\"inMeeting\":true", "Mute mic"]);
        // With the "&" of its title: the script says "Stand-in QA".
        assert_eq!(
            found,
            meeting_line(
                "Stand-in Q&A | Microsoft Teams",
                &[
                    (MIC.into(), true),
                    (CAM.into(), true),
                    (HAND.into(), true),
                    ("React".into(), true),
                    (CHAT.into(), true),
                    (SHARE.into(), false),
                    ("Leave (Ctrl+Shift+H)".into(), true),
                ]
            )
        );
        let meeting = bridge.window.unwrap();

        // Another program's window comes in front of the meeting, and has the focus. It has a hang-up button and a
        // microphone of Teams' ids: were it Teams', it would be the meeting from the next look on.
        let (_other, look_alike) = look_alike(&mut pc);
        assert_eq!(pc.pc.has_hang_up(look_alike), Ok(true));
        let first = desktop_windows()
            .into_iter()
            .find(|window| [meeting, look_alike].contains(window));
        assert_eq!(first, Some(look_alike));
        let from = Instant::now();
        while in_front() != look_alike {
            assert!(
                from.elapsed() < Duration::from_secs(10),
                "the look-alike did not get the focus: was a key or the mouse used?"
            );
            thread::sleep(Duration::from_millis(100));
        }
        // The windows are looked through and the meeting is read, a few times over. It is still the stand-in's,
        // nothing new is said, and the look-alike is still in front: the bridge asks for no focus.
        for _ in 0..5 {
            bridge.line(&mut pc, "not a command");
            bridge.pass(&mut pc);
        }
        assert_eq!(bridge.window, Some(meeting));
        assert!(pc.said.is_empty(), "{:?}", pc.said);
        assert_eq!(in_front(), look_alike);

        // The microphone is a switch to UI Automation, the others are buttons.
        for (line, said) in [
            ("mute", "\"isMuted\":true"),
            // The stand-in makes its buttons anew at this press: the ones the bridge has are gone, and it finds the
            // new ones.
            ("video", "\"isVideoOn\":true"),
            ("hand", "\"isHandRaised\":true"),
            ("chat", "\"hasUnreadMessages\":true"),
            ("MUTE", "\"isMuted\":false"),
            ("react like", "\"title\":\"Like sent\""),
            ("react applause", "\"title\":\"Applause sent\""),
            // A disabled button takes no press, and is not tried as a switch after that.
            (
                "share",
                "couldn\\u0027t press \\u0027share\\u0027: The operation is not allowed on a nonenabled element.\"",
            ),
            ("react", "command \\u0027react\\u0027 failed"),
        ] {
            bridge.line(&mut pc, line);
            until_said(&mut bridge, &mut pc, &[said]);
        }
        // What is in front after a press is not the bridge's to say. Here it was the stand-in, from the first press
        // on, with the script as well: Edge brings its window to the front when something in it is pressed through
        // UI Automation. Whether Teams does is not known here. No third window came to the front.
        assert!([look_alike, meeting].contains(&in_front()));
        // No key came, neither to the look-alike nor to the stand-in, and nothing of the look-alike was pressed:
        // either would be in the title from then on.
        let title = |pc: &mut Ours, window| pc.pc.title(window);
        assert_eq!(
            title(&mut pc, meeting).as_deref(),
            Ok("Applause sent | Microsoft Teams")
        );
        assert_eq!(title(&mut pc, look_alike).as_deref(), Ok(LOOK_ALIKE));

        bridge.line(&mut pc, "leave");
        until_said(&mut bridge, &mut pc, &[NOT_IN_MEETING]);
        // It was the stand-in that was left: its title says so a moment later.
        let from = Instant::now();
        while title(&mut pc, meeting).as_deref() != Ok("Call ended | Microsoft Teams") {
            assert!(
                from.elapsed() < Duration::from_secs(10),
                "the stand-in was not left"
            );
            thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(title(&mut pc, look_alike).as_deref(), Ok(LOOK_ALIKE));
    }

    #[test]
    #[ignore = "opens a window of Microsoft Edge with a stand-in for a meeting, and ends that Edge"]
    fn teams_live_a_meeting_window_that_closes_is_gone_with_the_next_pass() {
        let (mut browser, mut pc) = stand_in();
        let mut bridge = Bridge::start(&mut pc);
        until_said(&mut bridge, &mut pc, &["\"inMeeting\":true", "Mute mic"]);
        let window = bridge.window.unwrap();
        // The clock stands still from here, so it is not time to look through the windows again.
        pc.clock = Some(pc.pc.now());
        // The window goes with its Edge, which is ended and not asked to close: after one was asked to, an Edge
        // without a window was found running with the user's own profile, and stayed.
        browser.program.kill().unwrap();
        let from = Instant::now();
        while pc.pc.title(window) != Err(Unread::Gone) {
            assert!(
                from.elapsed() < Duration::from_secs(30),
                "the window is still there"
            );
        }
        bridge.pass(&mut pc);
        assert_eq!(pc.said, [NOT_IN_MEETING]);
    }

    #[test]
    #[ignore = "opens a window of Microsoft Edge with a stand-in for a meeting, and reads it for a few minutes"]
    fn teams_live_thousands_of_passes_leave_its_memory_as_it_was() {
        // The script's UI Automation keeps some memory with every call, which is why it collects and starts anew.
        // Here 20000 passes are 2 hours and 13 minutes of a meeting by the clock, which is moved on by hand: 4000
        // looks through the windows with a search for the hang-up button, and a press every 50 passes, after which
        // the seven buttons are looked for again. Every 100 passes the choices of the reactions are looked for too.
        let (_browser, mut pc) = stand_in();
        let mut bridge = Bridge::start(&mut pc);
        until_said(&mut bridge, &mut pc, &["\"inMeeting\":true", "Mute mic"]);
        let window = bridge.window.unwrap();
        pc.clock = Some(pc.pc.now());
        let mut weighed = Vec::new();
        let mut said = 0;
        for pass in 1..=20_000 {
            pc.wait(PASS_EVERY);
            if pass % 50 == 0 {
                bridge.line(&mut pc, "mute");
            }
            if pass % 100 == 0 {
                assert!(!pc.pc.choices(window).unwrap().is_empty());
            }
            bridge.pass(&mut pc);
            said += pc.said.len();
            pc.said.clear();
            if pass % 2000 == 0 {
                weighed.push(private_bytes() >> 10);
                println!("after {pass} passes: {} KB", weighed[weighed.len() - 1]);
            }
        }
        // Every press was seen: the microphone went off or on.
        assert_eq!(said, 400);
        assert!(bridge.window.is_some());
        // What the first passes take is kept for good. After that it has no more at the end than 1 MB over it.
        assert!(
            weighed[9] < weighed[0] + 1024,
            "its memory grew: {weighed:?} KB"
        );
    }
}
