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
// The timing is the script's, but for how long a window without a meeting is left alone (below). The buttons it has
// are read every 400 ms. The windows are looked through for the meeting every 2 seconds, with every pass while there is
// no meeting, and right after a line from the helper. A window without a hang-up button is searched again only when
// it is new, when its title changed, or some time later: a search goes through everything in the window.
//
// A button is pressed the first way it takes: as a button (Invoke), as a switch (Toggle), or by opening and closing it
// (ExpandCollapse: opened when it is closed or partly open, closed when it is open). The script does the same.
//
// What was seen in Teams, and is why some of this is as it is:
//   - Share, Chat and React take only ExpandCollapse, and so does Leave while the screen is shared. The microphone,
//     the camera and, otherwise, Leave take Invoke
//   - the reactions are buttons with ids (like-button, heart-button, applause-button, laugh-button,
//     surprised-button); the one for "love" is named "Love". They are found by their ids. A reaction that is in the
//     window already, because the menu is open, is pressed without the React button. Names count only when no
//     reaction showed by its id in the 2.5 seconds the menu is given, and then at the last look alone, and only
//     for what was not in the window before the menu was asked for: other things in the window can have such a
//     name (the chat has a "Like" on its messages)
//   - the button for the hand (raisehands-button) is inside the reactions menu, and only in the window while that
//     menu is open. So "hand" presses the button when it is in the window, and else opens the reactions menu and
//     presses it there. Nothing else in the window shows whether the hand is up: see "the hand" below
//   - while the reactions menu or the share tray is open, the window has none of the seven buttons: only what is in
//     the menu or the tray
//   - while the screen is shared, Teams has more windows. One of them has a share button of its own. Only a window
//     with a hang-up button is the meeting, and only the meeting's buttons are pressed
//
// Unlike the script:
//   - a window without a hang-up button is searched again after 50 times as long as its last search took, but not
//     before 3 seconds have passed and not after 30. The script, whose search is the slow one, waits 30 seconds. The
//     screen before a meeting is joined is such a window, so a meeting shows a few seconds after it is joined, where
//     it can take 30 with the script
//   - a window that was the meeting and has no hang-up button any more stays the meeting for up to 60 seconds, while
//     its title is the same: the reactions menu or the share tray is open in it. Nothing is said of it in that
//     time, so that the last thing said stands, and its buttons are looked for with every pass. A press of a
//     button that is not there fails, and says so. When the buttons are back it goes on as before. When the window
//     is gone, its title changed or the 60 seconds are over, there is no meeting, and the window is one without a
//     hang-up button like any other. So it is at once when the bridge itself pressed Leave: what stays of that
//     window is no meeting. (If the hang-up button is still there 10 seconds after that press, the meeting was not
//     left, and its window is kept again.) The script says "not in a meeting" as soon as the hang-up button is not
//     found, and searches the window again 30 seconds later
//   - what was last known of the hand is kept for as long as the meeting lasts, and said while its button is not in
//     the window: what the name of the button said when it was last read, and the other way round than that name
//     after each press of it by the bridge. The name the button had at such a press is not remembered for 5
//     seconds: Teams gives the button its new name a moment after the press, and the look that follows a press
//     still reads the old one. While the button is in the window, its name is what is said, as with the script,
//     which says the hand is down whenever the button is not there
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
//   - a window that was searched and is closed is forgotten 30 seconds after its last search. The script keeps
//     every one it ever searched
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
//     time fails and says so ("The operation has timed out."), after the one call that got no answer: the other ways
//     to press are not tried. A window that has a hang-up button, but gives no answer in time when it is first
//     searched for its seven buttons, is no meeting yet: "not in a meeting" is said, and it is searched again two
//     seconds after that search gave up, not with the next pass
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

use windows::core::{Error, Interface, BOOL};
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
    CUIAutomation8, ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded,
    ExpandCollapseState_PartiallyExpanded, IUIAutomation2, IUIAutomationCacheRequest,
    IUIAutomationCondition, IUIAutomationElement, IUIAutomationElementArray,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, IUIAutomationTogglePattern,
    TreeScope_Descendants, UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId,
    UIA_ControlTypePropertyId, UIA_ExpandCollapsePatternId, UIA_InvokePatternId,
    UIA_IsEnabledPropertyId, UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_TogglePatternId,
    UIA_E_ELEMENTNOTAVAILABLE, UIA_E_ELEMENTNOTENABLED, UIA_E_TIMEOUT, UIA_PATTERN_ID,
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
/// A window without a hang-up button is searched again after so many times as long as its last search took, but no
/// sooner and no later than this. After the longest of these a window that is closed is forgotten.
const SEARCH_AGAIN_TIMES: u32 = 50;
const SEARCH_AGAIN_AT_LEAST: Duration = Duration::from_secs(3);
const SEARCH_AGAIN_AT_MOST: Duration = Duration::from_secs(30);
/// The meeting's window is kept for this long without its hang-up button.
const KEPT_WITHOUT_BUTTONS: Duration = Duration::from_secs(60);
/// For so long after the bridge pressed Leave, the meeting's window is not kept without its hang-up button. A window
/// that still has the button then is a meeting that was not left.
const LEFT_FOR: Duration = Duration::from_secs(10);
/// For so long after the bridge pressed the button for the hand, the name the button had before does not count:
/// Teams gives it its new name a moment after the press.
const HAND_RENAMED_WITHIN: Duration = Duration::from_secs(5);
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
const HAND_ID: &str = "raisehands-button";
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
    (Key::Hand, "hand", HAND_ID),
    (Key::React, "react", "reaction-menu-button"),
    (Key::Chat, "chat", "chat-button"),
    (Key::Share, "share", "share-button"),
    (Key::Leave, "leave", HANG_UP_ID),
];

/// What the widget calls the reactions, the ids of their buttons in Teams' menu, and the names those go by where none
/// has the id. The first name is Teams' own.
const REACTIONS: [(&str, &str, &[&str]); 5] = [
    ("like", "like-button", &["Like"]),
    ("love", "heart-button", &["Love", "Heart"]),
    ("applause", "applause-button", &["Applause"]),
    ("wow", "surprised-button", &["Surprised"]),
    ("laugh", "laugh-button", &["Laugh"]),
];

/// A button's name and whether it is enabled. A button that is not there has no name and is not enabled.
type Seen = [(String, bool); BUTTONS.len()];
/// The same as it was read. None for a button that is not there, or gave no answer.
type Glance = [Option<(String, bool)>; BUTTONS.len()];

/// How long a window without a hang-up button is left alone, when searching it took so long.
fn search_again_after(took: Duration) -> Duration {
    took.saturating_mul(SEARCH_AGAIN_TIMES)
        .clamp(SEARCH_AGAIN_AT_LEAST, SEARCH_AGAIN_AT_MOST)
}

/// The line for a meeting, with the keys in the script's order. Whether the hand is up is not always in the name of
/// its button: see "the hand".
fn meeting_line(window_title: &str, seen: &Seen, hand_raised: bool) -> String {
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
        ("isHandRaised", hand_raised),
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

/// How far open something is that opens and closes: UI Automation's ExpandCollapseState.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Opened {
    Collapsed,
    Expanded,
    PartlyExpanded,
    /// It is neither to be opened nor to be closed.
    Leaf,
}

/// A button or menu item of a window: its id, its name and the thing itself.
type Choice<B> = (String, String, B);

/// Of the buttons and menu items that a look at a window found, presses the ones with this id until one takes it.
/// The name of the one that did. `menu_seen` is set when a reaction is among them by its id.
fn press_by_id<P: Pc>(
    pc: &mut P,
    choices: &[Choice<P::Button>],
    id: &str,
    menu_seen: &mut bool,
) -> Option<String> {
    *menu_seen |= choices
        .iter()
        .any(|(its, _, _)| REACTIONS.iter().any(|(_, known, _)| known == its));
    choices
        .iter()
        .filter(|(its, _, _)| its == id)
        .find(|(_, _, choice)| press_it(pc, choice).is_ok())
        .map(|(_, name, _)| name.clone())
}

/// Presses a button or a menu item the first way it takes: as a button, as a switch, or by opening it when it is
/// closed or partly open and closing it when it is open. Teams' Share, Chat and React take only the last.
fn press_it<P: Pc>(pc: &mut P, button: &P::Button) -> Result<(), Failure> {
    if let Some(pressed) = pc.invoke(button) {
        return pressed;
    }
    if let Some(pressed) = pc.toggle(button) {
        return pressed;
    }
    match pc.opened(button) {
        Some(Ok(Opened::Collapsed | Opened::PartlyExpanded)) => pc.open(button, true),
        Some(Ok(Opened::Expanded)) => pc.open(button, false),
        Some(Ok(Opened::Leaf)) | None => Err(Failure(NO_PATTERN.into())),
        Some(Err(why)) => Err(why),
    }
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
    /// Whether there is a hang-up button somewhere in the window: then it is a meeting. And how long the search
    /// took.
    fn has_hang_up(&mut self, window: isize) -> Result<(bool, Duration), Failure>;
    /// Everything in the window that has the AutomationId of one of the seven buttons, with that id, in the order
    /// it is in the window.
    fn buttons(&mut self, window: isize) -> Result<Vec<(String, Self::Button)>, Failure>;
    /// A button's name and whether it is enabled, as they are now.
    fn read(&mut self, button: &Self::Button) -> Result<(String, bool), Unread>;
    /// Presses it the way a button is pressed. None when it is not to be pressed that way. Of these three, one that
    /// got no answer in time is an error: nothing more is to be asked of a Teams that hangs.
    fn invoke(&mut self, button: &Self::Button) -> Option<Result<(), Failure>>;
    /// Presses it the way a switch is. None when it is none.
    fn toggle(&mut self, button: &Self::Button) -> Option<Result<(), Failure>>;
    /// How far open it is. None when it is nothing that opens and closes.
    fn opened(&mut self, button: &Self::Button) -> Option<Result<Opened, Failure>>;
    /// Opens it, or closes it.
    fn open(&mut self, button: &Self::Button, open: bool) -> Result<(), Failure>;
    /// All buttons in the window, then all menu items, each kind in the order it is in the window, with their
    /// AutomationIds and their names.
    fn choices(&mut self, window: isize) -> Result<Vec<(String, String, Self::Button)>, Failure>;
    /// Whether these two are one and the same thing in a window. True as well when that can't be told.
    fn same(&mut self, one: &Self::Button, other: &Self::Button) -> bool;
    /// The memory that is this process's own, in MB.
    fn megabytes(&mut self) -> u64;
}

// ---------- the bridge ----------

/// What reading the meeting's window gave.
enum Read {
    /// The line for the meeting as it is.
    Line(String),
    /// The window does not answer in time, its buttons are just being made anew, or it is kept without them: there is
    /// nothing to say.
    Nothing,
    /// The window is not there any more, or is no meeting any more.
    Gone,
}

/// A window that was searched and had no hang-up button.
struct Searched {
    /// Its title then.
    title: String,
    at: Duration,
    /// How long it is left alone from then on.
    wait: Duration,
}

struct Bridge<B> {
    /// The meeting's window.
    window: Option<isize>,
    /// Its buttons, in the order of Key. None: there was none when they were looked for.
    buttons: [Option<B>; BUTTONS.len()],
    /// The title it had when it was last read with its hang-up button. None: it never was.
    known_as: Option<String>,
    /// Since when its hang-up button is not to be found. None: it was, at the last search.
    lost: Option<Duration>,
    /// When the bridge pressed Leave, if the meeting was not seen to go on since: see LEFT_FOR.
    left: Option<Duration>,
    /// Whether the hand is up, as far as that is known: see "the hand".
    hand_raised: bool,
    /// The name the button for the hand had when the bridge last pressed it, and when that was. None once the button
    /// was read with a name that counts.
    hand_pressed: Option<(String, Duration)>,
    /// When the windows were last looked through. None: they are at the next pass.
    looked: Option<Duration>,
    /// The last look found a window with a hang-up button that could not be searched for its buttons: there is no
    /// meeting, and still the windows are not looked through with every pass.
    unsearched: bool,
    /// The windows that were searched and had no hang-up button.
    searched: HashMap<isize, Searched>,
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
            known_as: None,
            lost: None,
            left: None,
            hand_raised: false,
            hand_pressed: None,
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

    /// The meeting is over: what was known of it is forgotten.
    fn leave_window(&mut self) {
        self.window = None;
        self.buttons = Default::default();
        self.known_as = None;
        self.lost = None;
        self.left = None;
        self.hand_raised = false;
        self.hand_pressed = None;
    }

    /// Whether the meeting's window, which has this title now, is kept though its hang-up button is not to be found:
    /// for up to 60 seconds from when that was first seen, and only with the title it had as a meeting. In Teams the
    /// window has none of its buttons while the reactions menu or the share tray is open in it. A window that was
    /// never read as a meeting is not kept, and neither is one in which the bridge just pressed Leave: what is left
    /// of that is no meeting, whatever its title.
    fn holds(&mut self, now: Duration, title: &str) -> bool {
        if self.left.is_some() || self.known_as.as_deref() != Some(title) {
            return false;
        }
        let since = *self.lost.get_or_insert(now);
        now.saturating_sub(since) < KEPT_WITHOUT_BUTTONS
    }

    /// The first window of Teams that has a hang-up button, the one in front first. The meeting's own counts as one
    /// while it is kept without.
    fn find_meeting_window(
        &mut self,
        pc: &mut impl Pc<Button = B>,
        now: Duration,
    ) -> Option<isize> {
        let windows = pc.windows();
        // What was searched too long ago to count is only kept for the windows that are still there.
        self.searched.retain(|window, searched| {
            now.saturating_sub(searched.at) < SEARCH_AGAIN_AT_MOST || windows.contains(window)
        });
        for window in windows {
            let current = self.window == Some(window);
            let title = match pc.title(window) {
                Ok(title) => title,
                // The meeting's window does not answer in time: it is kept until it does, or is gone.
                Err(Unread::Hung) if current => return Some(window),
                Err(_) => continue,
            };
            // The meeting's window is without its hang-up button. Its buttons are looked for when it is read, with
            // every pass, and that also says when it is kept no longer.
            if current && self.lost.is_some() {
                return Some(window);
            }
            // Searching a window goes through everything in it, so that is only done when it is new, when its title
            // changed, or some time after the last search: the longer, the longer that search took.
            if let Some(searched) = self.searched.get(&window) {
                if same_word(&searched.title, &title)
                    && now.saturating_sub(searched.at) < searched.wait
                {
                    continue;
                }
            }
            match pc.has_hang_up(window) {
                Ok((true, _)) => {
                    self.searched.remove(&window);
                    return Some(window);
                }
                Ok((false, _)) if current && self.holds(now, &title) => return Some(window),
                Ok((false, took)) => {
                    let wait = search_again_after(took);
                    self.searched.insert(
                        window,
                        Searched {
                            title,
                            at: now,
                            wait,
                        },
                    );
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
        if self.buttons[Key::Leave as usize].is_some() {
            self.lost = None;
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
                if self.window != Some(window) {
                    self.leave_window();
                    self.window = Some(window);
                    if self.find_buttons(pc).is_err() {
                        // It has a hang-up button, so it is not one of the windows that are left alone for a while.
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
    fn glance(&self, pc: &mut impl Pc<Button = B>) -> Result<Glance, Unread> {
        let mut glance = Glance::default();
        for (button, read) in self.buttons.iter().zip(&mut glance) {
            let Some(button) = button else {
                continue;
            };
            match pc.read(button) {
                Ok(now) => *read = Some(now),
                // It has no name and can't be pressed, as for the script.
                Err(Unread::Other) => {}
                Err(why) => return Err(why),
            }
        }
        Ok(glance)
    }

    // ---------- the hand ----------
    // Here, in is_hand_raised and in hand() is all that is done about the hand. In Teams as it was last seen, its
    // button is inside the reactions menu, and only in the window while that menu is open. Nothing else in the window
    // was seen to show whether the hand is up.

    /// The button for the hand was read with this name, which says whether the hand is up: that is remembered. But
    /// the name it had when the bridge pressed it is not, for 5 seconds from the press: Teams gives the button its
    /// new name a moment after the press, and a look before that would take back what the press did.
    fn hand_named(&mut self, name: &str, now: Duration) {
        if let Some((pressed_as, at)) = &self.hand_pressed {
            if pressed_as == name && now.saturating_sub(*at) < HAND_RENAMED_WITHIN {
                return;
            }
        }
        self.hand_raised = is_hand_raised(name);
        self.hand_pressed = None;
    }

    /// What is said of the buttons that were read, and whether the hand is up. While the button for the hand is in
    /// the window, its name says that, as for the script. When it is not, the hand is as it is remembered (down,
    /// when nothing is), and can be raised or lowered when the reactions menu can be opened.
    fn seen(&mut self, glance: Glance, now: Duration) -> (Seen, bool) {
        let hand_raised = match &glance[Key::Hand as usize] {
            Some((name, _)) => {
                self.hand_named(name, now);
                is_hand_raised(name)
            }
            None => self.hand_raised,
        };
        let in_the_window = self.buttons[Key::Hand as usize].is_some();
        let mut seen = glance.map(Option::unwrap_or_default);
        if !in_the_window {
            seen[Key::Hand as usize] = (String::new(), seen[Key::React as usize].1);
        }
        (seen, hand_raised)
    }

    /// Raises or lowers the hand: with its button in the meeting's window, or else with the one in the reactions
    /// menu, which is opened for it as for a reaction. After a press the hand is remembered the other way round
    /// than the name of the button said before it. The menu is not closed after a press: a reaction does not do
    /// that either.
    fn hand(&mut self, pc: &mut impl Pc<Button = B>) -> Result<(), Failure> {
        const WORD: &str = "hand";
        // The button in the window, and the name it has before it is pressed.
        let mut name = None;
        for found_anew in [false, true] {
            if found_anew || self.buttons[Key::Hand as usize].is_none() {
                self.find_buttons(pc)?;
            }
            let Some(button) = self.buttons[Key::Hand as usize].clone() else {
                break;
            };
            match pc.read(&button) {
                Ok((its, _)) => name = Some(its),
                // A Teams that does not answer is not asked again.
                Err(Unread::Hung) => return Err(Failure(TIMED_OUT.into())),
                // The one the bridge has is gone with the menu it was in, which closed since the last pass: the
                // hand is looked for again, and in the menu when it is not in the window.
                Err(Unread::Gone) if !found_anew => continue,
                Err(_) => {}
            }
            break;
        }
        let pressed = if self.buttons[Key::Hand as usize].is_some() {
            self.press(pc, Key::Hand, WORD)?
        } else if self.buttons[Key::React as usize].is_none() {
            self.log(pc, &format!("no '{WORD}' button in the meeting window"));
            false
        } else if !self.press(pc, Key::React, "react")? {
            false
        } else if let Some(its) = self.choose(pc, HAND_ID, &[], false, &[])? {
            name = Some(its);
            true
        } else {
            self.log(pc, &format!("no '{WORD}' button in the reactions menu"));
            // Closes the menu again.
            self.press(pc, Key::React, "react")?;
            false
        };
        if pressed {
            let now = pc.now();
            if let Some(name) = &name {
                self.hand_named(name, now);
            }
            self.hand_raised = !self.hand_raised;
            self.hand_pressed = name.map(|name| (name, now));
        }
        Ok(())
    }

    // ---------- reading and pressing ----------

    /// Reads the meeting in `window`.
    fn read(&mut self, pc: &mut impl Pc<Button = B>, window: isize, now: Duration) -> Read {
        let title = match pc.title(window) {
            Ok(title) => title,
            Err(Unread::Gone) => return Read::Gone,
            Err(Unread::Hung) => return Read::Nothing,
            // It is empty, as it is for the script.
            Err(Unread::Other) => String::new(),
        };
        // Without its hang-up button the window is only kept: its buttons are looked for with every pass.
        let without = self.lost.is_some() || self.buttons[Key::Leave as usize].is_none();
        if without && self.find_buttons(pc).is_err() {
            return Read::Nothing;
        }
        let mut glance = self.glance(pc);
        if glance == Err(Unread::Gone) {
            // Teams made its buttons anew: the old ones are of no use any more.
            if self.find_buttons(pc).is_err() {
                return Read::Nothing;
            }
            glance = self.glance(pc);
        }
        let Ok(glance) = glance else {
            return Read::Nothing;
        };
        // The hand is in the reactions menu, which is read here while the window is kept without its other buttons.
        let (seen, hand_raised) = self.seen(glance, now);
        if self.buttons[Key::Leave as usize].is_none() {
            return if self.holds(now, &title) {
                Read::Nothing
            } else {
                Read::Gone
            };
        }
        let line = meeting_line(&title, &seen, hand_raised);
        self.known_as = Some(title);
        // Leave was pressed a while ago, and the meeting is still there: it was not left.
        if self
            .left
            .is_some_and(|at| now.saturating_sub(at) >= LEFT_FOR)
        {
            self.left = None;
        }
        Read::Line(line)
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
            match self.read(pc, window, now) {
                Read::Line(line) => return Some(line),
                Read::Nothing => return None,
                Read::Gone => {}
            }
            // The window is gone, or is kept no longer. There may be another meeting, which is looked for at once:
            // also when the windows were just looked through, and this one closed right after.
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

    /// Presses a button of the meeting: see press_it. `word` is what the helper called it. Whether it was pressed;
    /// the error is for a window that can't be searched for its buttons any more.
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
        match press_it(pc, &button) {
            Ok(()) => {
                if key == Key::Leave {
                    self.left = Some(pc.now());
                }
                Ok(true)
            }
            Err(Failure(why)) => {
                self.log(pc, &format!("couldn't press '{word}': {why}"));
                self.find_buttons(pc)?;
                Ok(false)
            }
        }
    }

    /// Looks for a choice in the reactions menu, which was just asked for and takes a moment to be there, and presses
    /// it: the button or menu item with this id. One that has one of these names, as a reaction does, is pressed
    /// only when no reaction was in the window by its id in all that time (`menu_seen` says whether one was
    /// before), only at the last look, and only when it was not in the window before the menu was asked for
    /// (`before` is what was): the meeting's window can have other things with such a name, like the "Like" on a
    /// message of the chat. The name of the one that was pressed.
    fn choose(
        &mut self,
        pc: &mut impl Pc<Button = B>,
        id: &str,
        names: &[&str],
        mut menu_seen: bool,
        before: &[Choice<B>],
    ) -> Result<Option<String>, Failure> {
        let Some(window) = self.window else {
            return Ok(None);
        };
        let from = pc.now();
        let mut last = Vec::new();
        while pc.now().saturating_sub(from) < MENU_WAIT {
            pc.wait(MENU_LOOK_EVERY);
            let choices = pc.choices(window)?;
            let pressed = press_by_id(pc, &choices, id, &mut menu_seen);
            if pressed.is_some() {
                return Ok(pressed);
            }
            last = choices;
        }
        if menu_seen {
            return Ok(None);
        }
        for (_, name, choice) in &last {
            if names.iter().any(|want| is_reaction(name, want))
                && !before.iter().any(|(_, _, was)| pc.same(was, choice))
                && press_it(pc, choice).is_ok()
            {
                return Ok(Some(name.clone()));
            }
        }
        Ok(None)
    }

    /// Opens the reactions menu and presses the reaction in it. `word` is None for a line without one, which is an
    /// error in the script too.
    fn react(&mut self, pc: &mut impl Pc<Button = B>, word: Option<&str>) -> Result<(), Failure> {
        let word = word.ok_or_else(|| Failure(NO_REACTION_NAMED.into()))?;
        let Some((_, id, names)) = REACTIONS
            .iter()
            .find(|(known, _, _)| same_word(known, word))
        else {
            return Ok(());
        };
        // The menu may be open already: it is not closed after a press of the hand, and it can be opened in Teams
        // itself. Then the reaction is in the window, and is pressed without the React button, which Teams does not
        // have there meanwhile.
        let mut menu_seen = false;
        let mut before = Vec::new();
        if let Some(window) = self.window {
            match pc.choices(window) {
                Ok(choices) => {
                    if press_by_id(pc, &choices, id, &mut menu_seen).is_some() {
                        return Ok(());
                    }
                    before = choices;
                }
                // A Teams that does not answer is not asked again.
                Err(why) if why.0 == TIMED_OUT => return Err(why),
                // What is wrong with the window is said by the press of React, as it is by the script.
                Err(_) => {}
            }
        }
        if !self.press(pc, Key::React, "react")?
            || self.choose(pc, id, names, menu_seen, &before)?.is_some()
        {
            return Ok(());
        }
        self.log(
            pc,
            &format!("reaction '{}' not found in the reactions menu", names[0]),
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
        } else {
            match BUTTONS.iter().find(|(_, known, _)| same_word(known, word)) {
                Some((Key::Hand, _, _)) => self.hand(pc),
                Some((key, _, _)) => self.press(pc, *key, word).map(|_| ()),
                None => Ok(()),
            }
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

/// One of the ways to press a button, when the button takes it. None when it does not.
fn way<T: Interface>(
    button: &IUIAutomationElement,
    pattern: UIA_PATTERN_ID,
) -> windows::core::Result<Option<T>> {
    // SAFETY: a plain call, on the one thread that uses these objects.
    match unsafe { button.GetCurrentPatternAs::<T>(pattern) } {
        Ok(way) => Ok(Some(way)),
        // It hands back nothing, which comes through as an error without a code.
        Err(error) if error.code().is_ok() => Ok(None),
        Err(error) => Err(error),
    }
}

/// A way to press a button that is not the last one to be tried, pressed with `press`. When the button can't be
/// asked for it, the next way is tried, unless Teams does not answer: asking it once more would take as long again.
fn pressed<T: Interface>(
    button: &IUIAutomationElement,
    pattern: UIA_PATTERN_ID,
    press: impl FnOnce(T) -> windows::core::Result<()>,
) -> Option<Result<(), Failure>> {
    match way::<T>(button, pattern) {
        Ok(Some(way)) => Some(press(way).map_err(words)),
        Err(error) if unread(&error) == Unread::Hung => Some(Err(words(error))),
        _ => None,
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

    fn has_hang_up(&mut self, window: isize) -> Result<(bool, Duration), Failure> {
        let from = Instant::now();
        // SAFETY: plain calls, on the one thread that uses these objects.
        let found = unsafe {
            let window = self.uia.ElementFromHandle(hwnd(window)).map_err(words)?;
            found(window.FindFirst(TreeScope_Descendants, &self.hang_up))?.is_some()
        };
        Ok((found, from.elapsed()))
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
        // SAFETY: a plain call, on the one thread that uses these objects.
        pressed(
            button,
            UIA_InvokePatternId,
            |way: IUIAutomationInvokePattern| unsafe { way.Invoke() },
        )
    }

    fn toggle(&mut self, button: &Self::Button) -> Option<Result<(), Failure>> {
        // SAFETY: a plain call, on the one thread that uses these objects.
        pressed(
            button,
            UIA_TogglePatternId,
            |way: IUIAutomationTogglePattern| unsafe { way.Toggle() },
        )
    }

    fn opened(&mut self, button: &Self::Button) -> Option<Result<Opened, Failure>> {
        let way =
            match way::<IUIAutomationExpandCollapsePattern>(button, UIA_ExpandCollapsePatternId) {
                Ok(way) => way?,
                Err(error) => return Some(Err(words(error))),
            };
        // SAFETY: a plain call, on the one thread that uses these objects.
        let opened = unsafe { way.CurrentExpandCollapseState() }.map(|state| match state {
            state if state == ExpandCollapseState_Collapsed => Opened::Collapsed,
            state if state == ExpandCollapseState_Expanded => Opened::Expanded,
            state if state == ExpandCollapseState_PartiallyExpanded => Opened::PartlyExpanded,
            _ => Opened::Leaf,
        });
        Some(opened.map_err(words))
    }

    fn open(&mut self, button: &Self::Button, open: bool) -> Result<(), Failure> {
        let way = way::<IUIAutomationExpandCollapsePattern>(button, UIA_ExpandCollapsePatternId)
            .map_err(words)?
            .ok_or_else(|| Failure(NO_PATTERN.into()))?;
        // SAFETY: plain calls, on the one thread that uses these objects.
        unsafe {
            if open {
                way.Expand()
            } else {
                way.Collapse()
            }
        }
        .map_err(words)
    }

    fn choices(&mut self, window: isize) -> Result<Vec<(String, String, Self::Button)>, Failure> {
        let all = self.all(window, &self.buttons_and_menu_items)?;
        // SAFETY: plain calls; the kind, the id and the name came with each.
        let (buttons, menu_items): (Vec<_>, Vec<_>) = all.into_iter().partition(|choice| {
            unsafe { choice.CachedControlType() }.is_ok_and(|kind| kind == UIA_ButtonControlTypeId)
        });
        Ok(buttons
            .into_iter()
            .chain(menu_items)
            .map(|choice| {
                let (id, name) = unsafe { (choice.CachedAutomationId(), choice.CachedName()) };
                (text(id), text(name), choice)
            })
            .collect())
    }

    fn same(&mut self, one: &Self::Button, other: &Self::Button) -> bool {
        // SAFETY: a plain call.
        unsafe { self.uia.CompareElements(one, other) }.map_or(true, BOOL::as_bool)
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
    const NOT_AS_THE_SCRIPT: [&str; 9] = [
        "the-hand-is-in-the-reactions-menu",
        "the-buttons-leave-while-a-menu-is-open",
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
        /// How far open it is, when it is something that opens and closes.
        open: Option<Opened>,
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
        /// How often a button was asked for a way to press it.
        asked: usize,
        /// How long a search for the hang-up button is said to take. The clock does not move for it.
        search_takes: Duration,
    }

    /// How far open something is, by its letter in the golden file.
    fn opened_of(letter: char) -> Option<Opened> {
        match letter {
            'c' => Some(Opened::Collapsed),
            'x' => Some(Opened::Expanded),
            'p' => Some(Opened::PartlyExpanded),
            'l' => Some(Opened::Leaf),
            _ => None,
        }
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
                        open: f[5].chars().find_map(opened_of),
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
                "open" => {
                    let open = opened_of(f[2].chars().next().unwrap());
                    assert!(open.is_some(), "{line}");
                    self.thing(&f[1]).open = open;
                }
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
            match how {
                "expand" => self.thing(&id.to_string()).open = Some(Opened::Expanded),
                "collapse" => self.thing(&id.to_string()).open = Some(Opened::Collapsed),
                _ => {}
            }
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

        /// A button is asked for one of the ways to press it: None when it does not take that one, and an error
        /// when its window does not answer in time.
        fn way(&mut self, id: u32, takes: impl Fn(&Thing) -> bool) -> Option<Result<(), Failure>> {
            self.asked += 1;
            let hung = self.hung.clone();
            let thing = self.thing(&id.to_string());
            if hung.contains(&thing.window) {
                return Some(Err(Failure(TIMED_OUT.into())));
            }
            (!thing.gone && takes(thing)).then_some(Ok(()))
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

        fn has_hang_up(&mut self, window: isize) -> Result<(bool, Duration), Failure> {
            if !self.is_open(window) {
                return Err(Failure(NOT_AVAILABLE.into()));
            }
            self.did.push(format!("search\t{window}"));
            self.searchable(window)?;
            let found = !self
                .found(window, |thing| thing.automation_id == HANG_UP_ID)
                .is_empty();
            Ok((found, self.search_takes))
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
            let can = self.way(*button, |thing| thing.invoke)?;
            Some(can.and_then(|()| self.press(*button, "invoke")))
        }

        fn toggle(&mut self, button: &u32) -> Option<Result<(), Failure>> {
            let can = self.way(*button, |thing| thing.toggle)?;
            Some(can.and_then(|()| self.press(*button, "toggle")))
        }

        fn opened(&mut self, button: &u32) -> Option<Result<Opened, Failure>> {
            let can = self.way(*button, |thing| thing.open.is_some())?;
            Some(can.map(|()| self.thing(&button.to_string()).open.unwrap()))
        }

        fn open(&mut self, button: &u32, open: bool) -> Result<(), Failure> {
            // UI Automation refuses to open what is open, to close what is closed, and either for what does neither.
            let is = self.thing(&button.to_string()).open;
            let (how, not) = if open {
                ("expand", Opened::Expanded)
            } else {
                ("collapse", Opened::Collapsed)
            };
            assert!(
                is.is_some_and(|is| is != not && is != Opened::Leaf),
                "{how} of {button}, which is {is:?}"
            );
            self.press(*button, how)
        }

        fn choices(&mut self, window: isize) -> Result<Vec<(String, String, u32)>, Failure> {
            self.searchable(window)?;
            let mut choices = self.found(window, |thing| thing.kind == "button");
            choices.extend(self.found(window, |thing| thing.kind == "menuitem"));
            Ok(choices
                .into_iter()
                .map(|id| {
                    let thing = self.thing(&id.to_string());
                    (thing.automation_id.clone(), thing.name.clone(), id)
                })
                .collect())
        }

        fn same(&mut self, one: &u32, other: &u32) -> bool {
            one == other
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

    /// The line for a meeting whose hand is as the name of its button says.
    fn line_of(window_title: &str, seen: &Seen) -> String {
        let hand_raised = is_hand_raised(&seen[Key::Hand as usize].0);
        meeting_line(window_title, seen, hand_raised)
    }

    /// What the bridge says of the meeting of the harness's template.
    fn usual() -> String {
        format!(
            "out\t{}",
            line_of(TITLE, &seen(MIC, CAM, HAND, SHARE, CHAT))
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
            // The script leaves a window without a meeting alone for 30 seconds. So does the bridge when a search
            // takes 600 ms or longer, as it does here.
            let mut play = Play::default();
            play.pc.search_takes = Duration::from_millis(600);
            for (at, (step, theirs)) in steps.iter().enumerate() {
                let ours = play.step(step);
                assert_eq!(&ours, theirs, "{name}, step {at}: {step}");
            }
            compared += 1;
        }
        assert_eq!(compared, 33);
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
            let ours = line_of(title, &seen(mic, cam, hand, share, chat));
            if title.contains('&') {
                // The script is handed the window's title without its first "&", and says that one. Here the title
                // is said as it is: a_title_is_said_with_its_ampersands.
                let without = title.replacen('&', "", 1);
                assert_eq!(
                    &line_of(&without, &seen(mic, cam, hand, share, chat)),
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
                // As in the harness: it is there once "React" is pressed.
                &format!(
                    "element\t21\t501\t{kind}\t-\teih\t{}",
                    name.replace('\\', "\\\\")
                ),
                "on\t13\t0\tshown\t1\t21",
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
        format!("out\t{}", line_of(title, &seen))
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
        let without_camera = said(
            TITLE,
            [MIC, "", HAND, SHARE, CHAT],
            [true, false, true, true, true, true, true],
        );
        assert_eq!(
            played("one-button-is-gone"),
            [
                "pass",
                "search\t501",
                "buttons\t501",
                &usual(),
                "gone\t14",
                "pass",
                "buttons\t501",
                &without_camera,
                "pass",
                "pass",
                "pass",
                "pass",
                "search\t501",
                "pass",
                "line\tvideo",
                "pass",
                // It is looked for once more when it is asked for. The script tries to press the one it holds.
                "buttons\t501",
                "out\t{\"type\":\"log\",\"msg\":\"no \\u0027video\\u0027 button in the meeting window\"}",
                "search\t501",
                "pass",
            ]
        );
    }

    #[test]
    fn a_meeting_whose_buttons_go_and_come_back_in_its_window_is_not_said_to_be_over() {
        // The window stays, without the buttons. The script says a meeting without buttons until its next look at
        // the windows, then "not in a meeting", and finds the new buttons 30 seconds later. Here the window is kept
        // and nothing is said, while its buttons are looked for with every pass:
        // a_meeting_window_without_its_buttons_is_kept_for_sixty_seconds_and_no_longer.
        let again = said(
            TITLE,
            [MIC, "", "", "", ""],
            [true, false, false, false, false, false, true],
        );
        let mut expected = vec![
            "pass",
            "search\t501",
            "buttons\t501",
            &usual(),
            "pass",
            "gone\t11\t12\t13\t14\t15\t16\t17",
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
        for _ in 0..7 {
            expected.extend(["pass", "buttons\t501"].map(String::from));
        }
        expected.extend([&again, "tick\t30000", "pass", "search\t501", "pass"].map(String::from));
        assert_eq!(played("the-meeting-ends-in-its-window"), expected);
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
            Ok(seen(MIC, CAM, HAND, SHARE, CHAT).map(Some))
        );
        assert_eq!(play.pc.reads, 8);
    }

    // ---------- how a button is pressed ----------

    /// A meeting whose seven buttons, in the order of Key, have these flags of the golden file. They are the elements
    /// 1 to 7, and the bridge has found them.
    fn call(flags: [&str; 7]) -> Play {
        let mut play = Play::default();
        play.steps(&["procs\t100", "window\t501\t100\tCall | Microsoft Teams"]);
        for (at, ((_, word, id), flags)) in BUTTONS.iter().zip(flags).enumerate() {
            play.step(&format!(
                "element\t{}\t501\tbutton\t{id}\t{flags}\t{word}",
                at + 1
            ));
        }
        play.steps(&["begin", "pass"]);
        play
    }

    /// What the bridge does when these lines come from the helper, without the look at the windows after them.
    fn after(play: &mut Play, lines: &[&str]) -> Vec<String> {
        for line in lines {
            play.step(&format!("line\t{line}"));
        }
        let mut did = play.step("pass");
        did.retain(|did| !did.starts_with("search\t"));
        did
    }

    fn could_not_press(word: &str, why: &str) -> String {
        format!("out\t{{\"type\":\"log\",\"msg\":\"couldn\\u0027t press \\u0027{word}\\u0027: {why}\"}}")
    }

    #[test]
    fn a_button_that_only_opens_and_closes_is_opened_by_a_press_and_closed_by_the_next() {
        // Teams' Share, Chat and React are such buttons, and its Leave is one while the screen is shared.
        let mut play = call(["ei", "ei", "ei", "ec", "ec", "ec", "ec"]);
        assert_eq!(after(&mut play, &["chat"]), ["press\t5\texpand"]);
        assert_eq!(after(&mut play, &["chat"]), ["press\t5\tcollapse"]);
        assert_eq!(after(&mut play, &["chat"]), ["press\t5\texpand"]);
        assert_eq!(
            after(&mut play, &["share", "share", "leave"]),
            ["press\t6\texpand", "press\t6\tcollapse", "press\t7\texpand"]
        );
    }

    #[test]
    fn a_button_is_opened_when_it_is_partly_open_and_closed_when_it_is_open() {
        let mut play = call(["ei", "ei", "ei", "ep", "ex", "ec", "ei"]);
        assert_eq!(
            after(&mut play, &["react bogus", "chat", "share"]),
            ["press\t5\tcollapse", "press\t6\texpand"]
        );
        play.step("open\t5\tp");
        assert_eq!(after(&mut play, &["chat"]), ["press\t5\texpand"]);
        // Once it is open it is closed, also when it was the page that opened it.
        play.step("open\t6\tc");
        assert_eq!(after(&mut play, &["share"]), ["press\t6\texpand"]);
    }

    #[test]
    fn a_button_is_pressed_as_a_button_first_and_as_a_switch_second() {
        let mut play = call(["eitc", "eic", "eit", "etc", "etx", "ec", "ei"]);
        assert_eq!(
            after(&mut play, &["mute", "video", "hand", "chat", "share"]),
            [
                "press\t1\tinvoke",
                "press\t2\tinvoke",
                "press\t3\tinvoke",
                "press\t5\ttoggle",
                "press\t6\texpand",
            ]
        );
        // And the menu of the reactions is asked for in the same way.
        play.steps(&[
            "element\t8\t501\tbutton\tlike-button\teih\tLike",
            "on\t4\t0\tshown\t1\t8",
        ]);
        assert_eq!(
            after(&mut play, &["react like"]),
            ["press\t4\ttoggle", "press\t8\tinvoke"]
        );
    }

    #[test]
    fn a_button_that_takes_none_of_the_three_ways_is_not_pressed() {
        // One without any of them, and one that opens and closes by what it is, but is a leaf: it can do neither.
        let mut play = call(["e", "el", "ei", "ei", "ei", "ei", "ei"]);
        for word in ["mute", "video"] {
            assert_eq!(
                after(&mut play, &[word]),
                [
                    could_not_press(word, "Unsupported Pattern."),
                    "buttons\t501".to_string()
                ]
            );
        }
        // A disabled one takes no press in the one way it has.
        play.steps(&["open\t2\tc", "enabled\t2\t0"]);
        assert_eq!(
            after(&mut play, &["video"])[0],
            could_not_press(
                "video",
                "The operation is not allowed on a nonenabled element."
            )
        );
    }

    #[test]
    fn a_teams_that_hangs_is_asked_for_one_way_to_press_and_not_for_three() {
        // Every call that gets no answer takes as long as it gets.
        for flags in ["ei", "et", "ec", "e"] {
            let mut play = call([flags, "ei", "ei", "ei", "ei", "ei", "ei"]);
            play.pc.hung.push(501);
            play.pc.asked = 0;
            let did = after(&mut play, &["mute"]);
            assert_eq!(
                did[0],
                could_not_press("mute", "The operation has timed out."),
                "{flags}"
            );
            assert_eq!(play.pc.asked, 1, "{flags}");
            // When it answers again, it is asked for each way until it takes one.
            play.pc.hung.clear();
            play.pc.asked = 0;
            after(&mut play, &["mute"]);
            let asked = ["ei", "et", "ec", "e"]
                .iter()
                .position(|known| *known == flags)
                .unwrap()
                .min(2)
                + 1;
            assert_eq!(play.pc.asked, asked, "{flags}");
        }
    }

    #[test]
    fn a_press_that_fails_in_the_way_a_button_takes_is_not_tried_in_the_next() {
        // A disabled switch that opens and closes as well says why it is not pressed, and is not asked for more.
        let mut play = call(["tc", "ei", "ei", "ei", "ei", "ei", "ei"]);
        play.pc.asked = 0;
        assert_eq!(
            after(&mut play, &["mute"])[0],
            could_not_press(
                "mute",
                "The operation is not allowed on a nonenabled element."
            )
        );
        // Whether it is pressed as a button, and whether as a switch.
        assert_eq!(play.pc.asked, 2);
    }

    #[test]
    fn a_reaction_is_pressed_in_the_first_way_it_takes() {
        // As the script does it in this session of the golden file: a leaf and a button without a way are passed
        // over, a disabled menu item is not pressed, and the first that takes a press gets it.
        let presses: Vec<String> = played("a-reaction-that-can-not-be-pressed")
            .into_iter()
            .filter(|did| did.starts_with("press\t") && !did.starts_with("press\t13\t"))
            .collect();
        assert_eq!(
            presses,
            [
                "press\t35\texpand",
                "press\t35\tcollapse",
                "press\t33\tinvoke",
                "press\t36\ttoggle"
            ]
        );
    }

    // ---------- Teams as it was seen ----------

    fn presses(did: &[String]) -> Vec<&str> {
        did.iter()
            .filter(|did| did.starts_with("press\t"))
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn a_reaction_is_the_button_with_its_id_and_none_is_pressed_for_its_name_where_reactions_have_ids(
    ) {
        let did = played("reactions-by-their-ids");
        assert_eq!(
            presses(&did),
            [
                // "Thumbs up" has the id, and "Like", which comes before it, does not.
                "press\t13\texpand",
                "press\t21\tinvoke",
                // Two have the id for "love". The first is disabled, the second is named "Love".
                "press\t13\texpand",
                "press\t22\tinvoke",
                // Nothing has the ids of these two, one of which has an id in other letters. Their names do not
                // count in a menu whose other reactions have their ids: the menu is closed again.
                "press\t13\texpand",
                "press\t13\tcollapse",
                "press\t13\texpand",
                "press\t13\tcollapse",
                // The one with the id is disabled: "Like" is not pressed in its place.
                "press\t13\texpand",
                "press\t13\tcollapse",
                // The one with the id is gone: nor is it then, while "love" is there by its id.
                "press\t13\texpand",
                "press\t13\tcollapse",
            ]
        );
        let not_found: Vec<&str> = outs(&did)
            .into_iter()
            .filter(|said| said.contains("not found in the reactions menu"))
            .collect();
        let named = |name: &str| {
            format!("out\t{{\"type\":\"log\",\"msg\":\"reaction \\u0027{name}\\u0027 not found in the reactions menu\"}}")
        };
        assert_eq!(
            not_found,
            [
                named("Applause"),
                named("Surprised"),
                named("Like"),
                named("Like")
            ]
        );
    }

    #[test]
    fn a_thing_named_like_a_reaction_is_not_pressed_where_reactions_have_ids() {
        // The chat of a meeting has a "Like" on its messages. Such things are in the window before the menu shows.
        let did = played("things-named-like-a-reaction");
        assert_eq!(
            presses(&did),
            [
                // The menu shows after 800 ms: "Like" (31) is there all the time, and the one with the id is pressed.
                "press\t13\texpand",
                "press\t21\tinvoke",
                // Nothing has the id for applause, but the menu has its reactions by their ids: the menu item named
                // "Applause" (33) is not pressed, and the menu is closed again.
                "press\t13\texpand",
                "press\t13\tcollapse",
                // No reaction has an id any more. "Love" (32) was in the window before the menu was asked for: it is
                // not pressed.
                "press\t13\texpand",
                "press\t13\tcollapse",
                // Another "Love" (34) comes with the menu: that one is.
                "press\t13\texpand",
                "press\t34\tinvoke",
            ]
        );
    }

    #[test]
    fn a_reaction_that_is_in_the_window_already_is_pressed_without_the_react_button() {
        // The menu is open when "react like" comes, then closed, and then left open by "react love".
        assert_eq!(
            presses(&played("a-reaction-while-the-menu-is-open")),
            [
                "press\t21\tinvoke",
                "press\t13\texpand",
                "press\t22\tinvoke",
                "press\t21\tinvoke",
            ]
        );
    }

    #[test]
    fn a_reaction_or_the_hand_after_the_hand_is_pressed_in_the_menu_that_is_still_open() {
        // As Teams is: while the reactions menu is open the window has neither the React button nor the others,
        // and a press of the hand is taken to leave the menu open.
        let mut play = Play::default();
        play.steps(&[
            "procs\t100",
            &format!("window\t501\t100\t{MEETING}"),
            "element\t13\t501\tbutton\treaction-menu-button\tec\tReact",
            "element\t15\t501\tbutton\tmicrophone-button\tei\tUnmute mic",
            "element\t17\t501\tbutton\thangup-button\tei\tLeave",
            "element\t21\t501\tbutton\tlike-button\teih\tLike",
            "element\t26\t501\tbutton\traisehands-button\teih\tRaise",
            "on\t13\t300\tshown\t0\t13\t15\t17",
            "on\t13\t300\tshown\t1\t21\t26",
            "on\t26\t0\tflip\t26\tRaise\tLower",
            "on\t21\t0\tshown\t0\t21\t26",
            "on\t21\t0\tshown\t1\t13\t15\t17",
            "on\t21\t0\topen\t13\tc",
            "begin",
            "pass",
        ]);
        let logs = |did: &[String]| did.iter().filter(|did| did.contains("\"log\"")).count();
        let did = after(&mut play, &["hand"]);
        assert_eq!(presses(&did), ["press\t13\texpand", "press\t26\tinvoke"]);
        play.steps(&["pass"; 3]);
        // The hand is in the window now, and so is the reaction: neither needs the React button.
        let did = after(&mut play, &["hand"]);
        assert_eq!((presses(&did), logs(&did)), (vec!["press\t26\tinvoke"], 0));
        let did = after(&mut play, &["hand", "react like"]);
        assert_eq!(
            (presses(&did), logs(&did)),
            (vec!["press\t26\tinvoke", "press\t21\tinvoke"], 0)
        );
        // The reaction closed the menu: the buttons are back, and the hand is said to be up.
        let said = outs(&did);
        assert_eq!(said.len(), 1, "{did:?}");
        assert!(said[0].contains("\"isHandRaised\":true,"));
    }

    #[test]
    fn a_teams_that_hangs_is_asked_once_for_a_reaction() {
        // It is not asked for its React button after it gave no answer to the look for the reaction.
        let mut play = usual_meeting();
        play.step("pass");
        play.pc.hung.push(501);
        play.pc.asked = 0;
        assert_eq!(
            after(&mut play, &["react like"]),
            ["out\t{\"type\":\"log\",\"msg\":\"command \\u0027react like\\u0027 failed: The operation has timed out.\"}"]
        );
        assert_eq!(play.pc.asked, 0);
        // Nor for a press of the hand, after it gave no answer when the button was read.
        assert_eq!(
            after(&mut play, &["hand"]),
            ["out\t{\"type\":\"log\",\"msg\":\"command \\u0027hand\\u0027 failed: The operation has timed out.\"}"]
        );
        assert_eq!(play.pc.asked, 0);
    }

    #[test]
    fn a_menu_that_comes_too_late_has_nothing_pressed_that_was_in_the_window_before() {
        // The menu shows 2.6 seconds after it was asked for. The "Like" of a message (31) was there all along: it is
        // not what the last look may press by its name.
        let did = played("a-menu-that-comes-too-late");
        assert_eq!(presses(&did), ["press\t13\texpand", "press\t13\tcollapse"]);
        assert!(did.contains(
            &"out\t{\"type\":\"log\",\"msg\":\"reaction \\u0027Like\\u0027 not found in the reactions menu\"}"
                .to_string()
        ));
    }

    #[test]
    fn a_reaction_is_not_pressed_for_its_name_when_reactions_had_ids_before_the_menu_was_asked_for()
    {
        // The menu is open with "like" in it by its id, and React closes it. What then comes is named "Love" and has
        // no id: it is no reaction of a menu that has its reactions by their ids.
        let mut play = Play::default();
        play.steps(&[
            "procs\t100",
            &format!("window\t501\t100\t{MEETING}"),
            "element\t13\t501\tbutton\treaction-menu-button\tex\tReact",
            "element\t17\t501\tbutton\thangup-button\tei\tLeave",
            "element\t21\t501\tbutton\tlike-button\tei\tLike",
            "element\t32\t501\tbutton\t-\teih\tLove",
            "on\t13\t0\tshown\tx\t21\t32",
            "begin",
            "pass",
        ]);
        let did = after(&mut play, &["react love"]);
        assert_eq!(presses(&did), ["press\t13\tcollapse", "press\t13\texpand"]);
        // Without the id before, it is one: it came after the menu was asked for.
        play.steps(&["gone\t21", "shown\t0\t32", "open\t13\tc"]);
        let did = after(&mut play, &["react love"]);
        assert_eq!(presses(&did), ["press\t13\texpand", "press\t32\tinvoke"]);
    }

    #[test]
    fn a_hand_button_that_is_gone_with_its_menu_is_looked_for_again_and_pressed_in_the_menu() {
        // The bridge found the button while the menu was open, and the menu closed since its last pass.
        let did = played("the-hand-that-was-found-is-gone");
        assert_eq!(
            presses(&did),
            [
                "press\t26\tinvoke",
                "press\t13\texpand",
                "press\t126\tinvoke"
            ]
        );
        assert!(!did.iter().any(|did| did.contains("\"log\"")), "{did:?}");
    }

    /// A meeting as Teams has it, with the hand in the reactions menu. The toolbar (13, 15, 17) is gone while the
    /// menu is open. A press of the hand (26) renames it 200 ms later, closes the menu after 300 ms, and the toolbar
    /// is back after 900 ms.
    fn a_hand_that_is_renamed_late() -> Play {
        let mut play = Play::default();
        play.steps(&[
            "procs\t100",
            &format!("window\t501\t100\t{MEETING}"),
            "element\t13\t501\tbutton\treaction-menu-button\tec\tReact",
            "element\t15\t501\tbutton\tmicrophone-button\tei\tUnmute mic",
            "element\t17\t501\tbutton\thangup-button\tei\tLeave",
            "element\t26\t501\tbutton\traisehands-button\teih\tRaise",
            "on\t13\t300\tshown\t0\t13\t15\t17",
            "on\t13\t300\tshown\t1\t26",
            "on\t26\t200\tflip\t26\tRaise\tLower",
            "on\t26\t300\tshown\t0\t26",
            "on\t26\t300\topen\t13\tc",
            "on\t26\t900\tshown\t1\t13\t15\t17",
            "begin",
            "pass",
        ]);
        play
    }

    #[test]
    fn a_hand_that_is_renamed_a_moment_after_its_press_is_remembered_as_it_was_pressed() {
        let mut play = a_hand_that_is_renamed_late();
        for raised in [true, false] {
            // The pass that follows the press at once finds the button in the open menu and reads it, under the
            // name it has for 200 ms more. That takes nothing back.
            let did = after(&mut play, &["hand"]);
            assert_eq!(presses(&did), ["press\t13\texpand", "press\t26\tinvoke"]);
            assert!(play.bridge.as_ref().unwrap().buttons[Key::Hand as usize].is_some());
            assert_eq!(outs(&did), [] as [&str; 0]);
            // The menu is closed before the next pass, and the hand is said as it was pressed once the toolbar is
            // back.
            let did = play.steps(&["pass"; 4]);
            let said = outs(&did);
            assert_eq!(said.len(), 1, "{did:?}");
            assert!(
                said[0].contains(&format!("\"isHandRaised\":{raised},")),
                "{said:?}"
            );
        }
    }

    #[test]
    fn a_press_of_the_hand_goes_by_the_name_the_button_has_and_not_by_what_is_remembered() {
        // The hand was raised in Teams itself, which the bridge can't see: its button is named "Lower" when the
        // menu is opened. The press lowers the hand, and nothing is said: it was never said to be up.
        let mut play = a_hand_that_is_renamed_late();
        play.step("name\t26\tLower");
        let did = after(&mut play, &["hand"]);
        assert_eq!(presses(&did), ["press\t13\texpand", "press\t26\tinvoke"]);
        assert_eq!(outs(&play.steps(&["pass"; 4])), [] as [&str; 0]);
        assert!(!play.bridge.as_ref().unwrap().hand_raised);
    }

    #[test]
    fn the_name_the_hand_had_when_it_was_pressed_counts_again_five_seconds_later() {
        // The button is one of the window's here, and a press leaves its name as it is: "Raise". It is gone after so
        // many passes, and what is then said is what is remembered.
        let remembered_after = |passes: usize, lines: &[&str]| {
            let mut play = said_meeting();
            assert_eq!(presses(&after(&mut play, lines)).len(), lines.len());
            let did = play.steps(&vec!["pass"; passes - 1]);
            assert_eq!(outs(&did), [] as [&str; 0]);
            play.step("gone\t12");
            let did = play.step("pass");
            !outs(&did).is_empty() && outs(&did)[0].contains("\"isHandRaised\":true,")
        };
        // For five seconds the name does not take back what the press did.
        assert!(remembered_after(1, &["hand"]));
        assert!(remembered_after(12, &["hand"]));
        // Then the hand is what the name says: the press did nothing.
        assert!(!remembered_after(14, &["hand"]));
        // A second press in that time is one of a hand that is up, whatever the name: it is down after it.
        assert!(!remembered_after(1, &["hand", "hand"]));
    }

    #[test]
    fn a_window_in_which_the_bridge_pressed_leave_is_not_kept() {
        // The window stays when the call is over, with its title and without its buttons.
        let mut play = said_meeting();
        play.step(&format!("on\t17\t0\tshown\t0\t{THE_SEVEN}"));
        let did = after(&mut play, &["leave"]);
        assert_eq!(did[0], "press\t17\tinvoke");
        assert_eq!(outs(&did), [NOT_IN_A_MEETING]);
        assert!(play.bridge.as_ref().unwrap().window.is_none());
        // It is a window without a hang-up button like any other, searched again three seconds later.
        assert_eq!(passes_with_a_search(&mut play, 17), [7, 15]);
        // Without that press the same window is kept, and nothing is said.
        let mut play = said_meeting();
        play.step(&format!("shown\t0\t{THE_SEVEN}"));
        assert_eq!(outs(&play.steps(&["pass"; 20])), [] as [&str; 0]);
        assert!(play.bridge.as_ref().unwrap().window.is_some());
    }

    #[test]
    fn a_meeting_that_goes_on_ten_seconds_after_leave_was_pressed_is_kept_again() {
        // Leave did not end the meeting: Teams asked, or opened a menu. So many passes later the buttons are gone.
        let said_when_the_buttons_go_after = |passes: usize| {
            let mut play = said_meeting();
            assert_eq!(after(&mut play, &["leave"]), ["press\t17\tinvoke"]);
            play.steps(&vec!["pass"; passes - 1]);
            play.step(&format!("shown\t0\t{THE_SEVEN}"));
            let did = play.steps(&["pass"; 8]);
            outs(&did).into_iter().map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(said_when_the_buttons_go_after(1), [NOT_IN_A_MEETING]);
        assert_eq!(said_when_the_buttons_go_after(24), [NOT_IN_A_MEETING]);
        assert_eq!(said_when_the_buttons_go_after(27), [] as [&str; 0]);
    }

    #[test]
    fn another_window_with_the_meetings_title_is_not_taken_for_it() {
        // It is in front of the meeting and has no hang-up button. Only the meeting's own window is kept without.
        let mut play = said_meeting();
        play.steps(&[&format!("window\t502\t100\t{TITLE}"), "front\t502"]);
        let did = play.steps(&["pass"; 20]);
        assert_eq!(outs(&did), [] as [&str; 0]);
        let bridge = play.bridge.as_ref().unwrap();
        assert_eq!((bridge.window, bridge.lost), (Some(501), None));
        // The meeting was not given up for it and found again: its buttons were not looked for anew, and what is
        // remembered of it stands.
        assert!(
            !did.iter().any(|did| did.starts_with("buttons\t")),
            "{did:?}"
        );
        assert!(bridge.known_as.is_some());
        // And it is searched as one without a meeting: once, and three seconds later.
        let searches = did.iter().filter(|did| *did == "search\t502").count();
        assert_eq!(searches, 2);
    }

    #[test]
    fn love_goes_by_both_of_its_names() {
        for name in ["Love", "Heart"] {
            let mut play = usual_meeting();
            play.steps(&[
                &format!("element\t21\t501\tbutton\t-\teih\t{name}"),
                "on\t13\t0\tshown\t1\t21",
                "pass",
            ]);
            assert_eq!(
                after(&mut play, &["react love"]),
                ["press\t13\texpand", "press\t21\tinvoke"],
                "{name}"
            );
        }
    }

    const MEETING: &str = "Meeting with someone | Microsoft Teams";

    /// What the bridge says of the meeting of the sessions that have one as Teams was seen to have it: muted, without
    /// a button for the hand in the window.
    fn seen_meeting(hand_raised: bool) -> String {
        let mut seen = seen("Unmute mic", "Turn camera on", "", "Share", "Chat");
        seen[Key::Leave as usize].0 = "Leave".into();
        format!("out\t{}", meeting_line(MEETING, &seen, hand_raised))
    }

    #[test]
    fn the_hand_in_the_window_is_pressed_there() {
        // As in Teams before: the button is one of the window's, and its name says whether the hand is up.
        let mut play = usual_meeting();
        play.steps(&["on\t12\t0\tflip\t12\tRaise\tLower hand", "pass"]);
        let raised = said(TITLE, [MIC, CAM, "Lower hand", SHARE, CHAT], [true; 7]);
        assert!(raised.contains("\"isHandRaised\":true"));
        assert_eq!(after(&mut play, &["hand"]), ["press\t12\tinvoke", &raised]);
        assert_eq!(after(&mut play, &["hand"]), ["press\t12\tinvoke", &usual()]);
        // The name decides, not the presses: a press that leaves the name as it is leaves the hand down.
        let mut play = said_meeting();
        assert_eq!(after(&mut play, &["hand"]), ["press\t12\tinvoke"]);
        play.step("name\t12\tLower hand");
        assert_eq!(play.step("pass"), [raised]);
    }

    #[test]
    fn the_hand_in_the_reactions_menu_is_pressed_there_and_remembered() {
        // The script presses the same, and says that the hand is down all along: it can't read the button.
        let ours = played("the-hand-is-in-the-reactions-menu");
        assert_eq!(
            ours,
            [
                "pass",
                "search\t501",
                "buttons\t501",
                &seen_meeting(false),
                "line\thand",
                "pass",
                // It is not among the buttons, which are looked for once more. Then the menu is opened.
                "buttons\t501",
                "press\t13\texpand",
                "press\t26\tinvoke",
                "search\t501",
                &seen_meeting(true),
                "pass",
                "line\thand",
                "pass",
                "buttons\t501",
                "press\t13\texpand",
                "press\t26\tinvoke",
                "search\t501",
                &seen_meeting(false),
                "pass",
            ]
        );
        assert!(seen_meeting(true).contains("\"isHandRaised\":true,"));
        assert!(seen_meeting(true).contains("\"canToggleHand\":true,"));
        let (_, steps) = sessions()
            .into_iter()
            .find(|(name, _)| *name == "the-hand-is-in-the-reactions-menu")
            .unwrap();
        let theirs: Vec<String> = steps.into_iter().flat_map(|(_, did)| did).collect();
        assert_eq!(presses(&ours), presses(&theirs));
        assert_eq!(presses(&theirs).len(), 4);
    }

    #[test]
    fn the_name_of_the_hands_button_counts_for_more_than_what_is_remembered() {
        // The menu stays open after the press, and the button says that the hand is still down.
        let mut play = Play::default();
        play.steps(&[
            "procs\t100",
            &format!("window\t501\t100\t{MEETING}"),
            "element\t13\t501\tbutton\treaction-menu-button\tec\tReact",
            "element\t15\t501\tbutton\tmicrophone-button\tei\tUnmute mic",
            "element\t17\t501\tbutton\thangup-button\tei\tLeave",
            "element\t26\t501\tbutton\traisehands-button\teih\tRaise",
            "on\t13\t300\tshown\t1\t26",
            "begin",
            "pass",
        ]);
        let did = after(&mut play, &["hand"]);
        assert_eq!(presses(&did), ["press\t13\texpand", "press\t26\tinvoke"]);
        // What is remembered is said until the button is read: it is none of the buttons the bridge has.
        assert!(
            did[did.len() - 1].contains("\"isHandRaised\":true,"),
            "{did:?}"
        );
        // The next "hand" looks for it, and presses it where it is: the menu is not opened again.
        let did = after(&mut play, &["hand"]);
        assert_eq!(presses(&did), ["press\t26\tinvoke"]);
        assert!(
            did[did.len() - 1].contains("\"isHandRaised\":false,"),
            "{did:?}"
        );
        assert!(did[did.len() - 1].contains("\"hand\":\"Raise\""), "{did:?}");
    }

    #[test]
    fn what_is_remembered_of_the_hand_is_forgotten_when_the_meeting_ends() {
        let mut play = Play::default();
        let meeting = |window: u32| {
            [
                format!("window\t{window}\t100\t{MEETING}"),
                format!("element\t{window}3\t{window}\tbutton\treaction-menu-button\tec\tReact"),
                format!("element\t{window}7\t{window}\tbutton\thangup-button\tei\tLeave"),
                format!("element\t{window}6\t{window}\tbutton\traisehands-button\teih\tRaise"),
                format!("on\t{window}3\t300\tshown\tx\t{window}6"),
                format!("on\t{window}6\t0\tshown\t0\t{window}6"),
            ]
        };
        play.step("procs\t100");
        for step in meeting(501) {
            play.step(&step);
        }
        play.steps(&["begin", "pass"]);
        let did = after(&mut play, &["hand"]);
        assert!(
            did[did.len() - 1].contains("\"isHandRaised\":true,"),
            "{did:?}"
        );
        // The hand does not come along to the next meeting, though nothing was said in between.
        play.step("close\t501");
        for step in meeting(502) {
            play.step(&step);
        }
        let did = play.step("pass");
        assert!(
            did[did.len() - 1].contains("\"isHandRaised\":false,"),
            "{did:?}"
        );
    }

    #[test]
    fn a_hang_up_button_that_only_opens_and_closes_is_pressed_and_the_sharing_bar_is_left_alone() {
        // While the screen is shared: the bar in front has a share button, but no hang-up button, and is no
        // meeting. Its button is element 91.
        let did = played("sharing-the-screen");
        assert_eq!(
            presses(&did),
            [
                "press\t16\texpand",
                "press\t16\tcollapse",
                "press\t17\texpand"
            ]
        );
        assert_eq!(
            did[..4],
            ["pass", "search\t503", "search\t502", "search\t501"]
        );
        // Once the meeting is left, "share" presses nothing: not the bar's button either.
        let left = did.iter().position(|did| did == NOT_IN_A_MEETING).unwrap();
        let no_button = "out\t{\"type\":\"log\",\"msg\":\"no \\u0027share\\u0027 button in the meeting window\"}";
        assert_eq!(
            did[left + 1..],
            [
                "line\tshare",
                "pass",
                no_button,
                "tick\t30000",
                "line\tshare",
                "pass",
                no_button,
                "search\t503",
                "search\t502",
                "pass"
            ]
        );
    }

    // ---------- a meeting window without its buttons ----------

    /// The usual meeting, said once. Its seven buttons are the elements 11 to 17.
    fn said_meeting() -> Play {
        let mut play = usual_meeting();
        assert_eq!(play.step("pass")[2], usual());
        play
    }

    const THE_SEVEN: &str = "11\t12\t13\t14\t15\t16\t17";

    /// The lines that were said, of what the bridge did.
    fn outs(did: &[String]) -> Vec<&str> {
        did.iter()
            .filter(|did| did.starts_with("out\t"))
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn a_meeting_window_without_its_buttons_is_kept_for_sixty_seconds_and_no_longer() {
        // Whether the buttons are gone for good, or are only not to be found while the ones the bridge has still
        // answer.
        for lose in [
            format!("gone\t{THE_SEVEN}"),
            format!("shown\t0\t{THE_SEVEN}"),
        ] {
            let mut play = said_meeting();
            // Up to the next look at the windows, which is the first to miss the ones that still answer.
            play.step(&lose);
            let mut did = play.steps(&["pass"; 5]);
            let lost = play.bridge.as_ref().unwrap().lost.unwrap();
            // 150 passes are 60 seconds.
            let left = 150 - (play.pc.clock - lost.as_millis() as u64) / 400;
            did.extend(play.steps(&vec!["pass"; left as usize]));
            assert_eq!(outs(&did), [] as [&str; 0], "{lose}");
            // Its buttons were looked for with every pass from when they were missed.
            let looked = did.iter().filter(|did| *did == "buttons\t501").count();
            assert_eq!(looked, 150, "{lose}");
            assert!(play.bridge.as_ref().unwrap().window.is_some());
            // Then there is no meeting, and the window is searched like any other without a hang-up button: now,
            // and three seconds later.
            assert_eq!(
                play.step("pass"),
                ["buttons\t501", "search\t501", NOT_IN_A_MEETING],
                "{lose}"
            );
            assert_eq!(passes_with_a_search(&mut play, 17), [7, 15], "{lose}");
        }
    }

    #[test]
    fn a_meeting_window_without_its_buttons_is_no_meeting_once_it_closes_or_is_renamed() {
        for end in ["close\t501", "title\t501\tCall ended | Microsoft Teams"] {
            let mut play = said_meeting();
            play.step(&format!("gone\t{THE_SEVEN}"));
            assert_eq!(outs(&play.steps(&["pass"; 12])), [] as [&str; 0]);
            play.step(end);
            let did = play.step("pass");
            assert_eq!(did[did.len() - 1], NOT_IN_A_MEETING, "{end}");
            assert!(play.bridge.as_ref().unwrap().window.is_none());
        }
        // A title in other letters is another title.
        let mut play = said_meeting();
        play.steps(&[&format!("gone\t{THE_SEVEN}"), "pass"]);
        play.step("title\t501\tWEEKLY SYNC | Microsoft Teams");
        assert_eq!(outs(&play.step("pass")), [NOT_IN_A_MEETING]);
    }

    #[test]
    fn the_buttons_of_a_meeting_window_that_was_kept_are_found_when_they_are_back() {
        let mut play = said_meeting();
        play.step(&format!("gone\t{THE_SEVEN}"));
        assert_eq!(outs(&play.steps(&["pass"; 40])), [] as [&str; 0]);
        // A press of a button that is not there fails, and says so.
        assert_eq!(
            after(&mut play, &["mute"]),
            [
                "buttons\t501",
                "out\t{\"type\":\"log\",\"msg\":\"no \\u0027mute\\u0027 button in the meeting window\"}",
                "buttons\t501",
            ]
        );
        // They come back as they were: there is nothing to say.
        play.steps(&[
            "element\t111\t501\tbutton\tchat-button\tec\tChat",
            "element\t112\t501\tbutton\traisehands-button\tei\tRaise",
            "element\t113\t501\tbutton\treaction-menu-button\tec\tReact",
            "element\t114\t501\tbutton\tvideo-button\tei\tTurn camera on (Ctrl+Shift+O)",
            "element\t115\t501\tbutton\tmicrophone-button\tet\tMute mic (Ctrl+Shift+M)",
            "element\t116\t501\tbutton\tshare-button\tec\tShare (Ctrl+Shift+E)",
            "element\t117\t501\tbutton\thangup-button\tei\tLeave (Ctrl+Shift+H)",
        ]);
        assert_eq!(play.step("pass"), ["buttons\t501"]);
        // From here on they are read, not looked for, and the window is searched with every look again.
        assert_eq!(play.steps(&["pass"; 5]), ["search\t501"]);
        assert_eq!(after(&mut play, &["mute"]), ["press\t115\ttoggle"]);
        // The next time they are missed, the sixty seconds begin anew, and what changed meanwhile is said then.
        play.step("gone\t111\t112\t113\t114\t115\t116\t117");
        assert_eq!(outs(&play.steps(&["pass"; 140])), [] as [&str; 0]);
        play.steps(&[
            "element\t215\t501\tbutton\tmicrophone-button\tet\tUnmute mic (Ctrl+Shift+M)",
            "element\t217\t501\tbutton\thangup-button\tei\tLeave (Ctrl+Shift+H)",
        ]);
        let unmuted = said(
            TITLE,
            ["Unmute mic (Ctrl+Shift+M)", "", "", "", ""],
            [true, false, false, false, false, false, true],
        );
        assert_eq!(play.step("pass"), ["buttons\t501", &unmuted]);
    }

    #[test]
    fn a_window_that_never_was_the_meeting_is_not_kept() {
        // It has some of the seven buttons, but no hang-up button: the screen before a meeting is joined, or the
        // bar of Teams while the screen is shared.
        let mut play = Play::default();
        play.steps(&[
            "procs\t100",
            "window\t501\t100\tWeekly sync | Microsoft Teams",
            "element\t15\t501\tbutton\tmicrophone-button\tei\tMute mic",
            "element\t16\t501\tbutton\tshare-button\tec\tShare",
            "begin",
        ]);
        assert_eq!(play.step("pass"), ["search\t501", NOT_IN_A_MEETING]);
        assert!(play.bridge.as_ref().unwrap().window.is_none());
        assert_eq!(
            after(&mut play, &["share"]),
            ["out\t{\"type\":\"log\",\"msg\":\"no \\u0027share\\u0027 button in the meeting window\"}"]
        );
        // It is searched like any window without a meeting, and never read.
        play.pc.reads = 0;
        assert_eq!(passes_with_a_search(&mut play, 150).len(), 18);
        assert_eq!(play.pc.reads, 150);
        assert!(play.bridge.as_ref().unwrap().window.is_none());
    }

    #[test]
    fn the_bridges_own_reaction_and_hand_do_not_end_the_meeting() {
        // As Teams was seen to be: while the reactions menu or the share tray is open, the window has nothing but
        // what is in those. The script says "not in a meeting" each time, and nothing more for 30 seconds.
        let did = played("the-buttons-leave-while-a-menu-is-open");
        assert_eq!(
            outs(&did),
            [
                seen_meeting(false),
                // The hand, once the buttons are back. The reaction before it left nothing to say.
                seen_meeting(true),
            ]
        );
        assert_eq!(
            presses(&did),
            [
                "press\t13\texpand",
                "press\t22\tinvoke",
                "press\t13\texpand",
                "press\t26\tinvoke",
                "press\t16\texpand",
                // The buttons that the bridge has still answer in this session, while they are not to be found.
                "press\t15\tinvoke",
                "press\t15\tinvoke",
            ]
        );
        let (_, steps) = sessions()
            .into_iter()
            .find(|(name, _)| *name == "the-buttons-leave-while-a-menu-is-open")
            .unwrap();
        let theirs: Vec<String> = steps.into_iter().flat_map(|(_, did)| did).collect();
        assert_eq!(
            outs(&theirs)
                .iter()
                .filter(|said| **said == NOT_IN_A_MEETING)
                .count(),
            1
        );
    }

    #[test]
    fn a_reaction_or_the_hand_in_a_window_whose_buttons_are_gone_meanwhile_is_pressed() {
        // The same, but the buttons that the bridge has are of no use once the menu is open: they are new ones when
        // they come back, as in the stand-in page.
        let mut play = Play::default();
        play.steps(&[
            "procs\t100",
            &format!("window\t501\t100\t{MEETING}"),
            "element\t13\t501\tbutton\treaction-menu-button\tec\tReact",
            "element\t15\t501\tbutton\tmicrophone-button\tei\tUnmute mic",
            "element\t17\t501\tbutton\thangup-button\tei\tLeave",
            "element\t21\t501\tbutton\tlike-button\teih\tLike",
            "element\t26\t501\tbutton\traisehands-button\teih\tRaise",
            "element\t113\t501\tbutton\treaction-menu-button\tech\tReact",
            "element\t115\t501\tbutton\tmicrophone-button\teih\tUnmute mic",
            "element\t117\t501\tbutton\thangup-button\teih\tLeave",
            "on\t13\t300\tgone\t13\t15\t17",
            "on\t13\t300\tshown\t1\t21\t26",
            "on\t26\t0\tflip\t26\tRaise\tLower",
            "on\t26\t0\tshown\t0\t21\t26",
            "on\t26\t900\tshown\t1\t113\t115\t117",
            "begin",
            "pass",
        ]);
        let did = after(&mut play, &["hand"]);
        assert_eq!(presses(&did), ["press\t13\texpand", "press\t26\tinvoke"]);
        assert_eq!(outs(&did), [] as [&str; 0]);
        // Nothing is said until the buttons are back, and then that the hand is up.
        let did = play.steps(&["pass"; 4]);
        let said = outs(&did);
        assert_eq!(said.len(), 1, "{did:?}");
        assert!(
            said[0].contains("\"isHandRaised\":true,") && said[0].contains("\"canLeave\":true,")
        );
        assert_eq!(after(&mut play, &["mute"]), ["press\t115\tinvoke"]);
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

    /// A window of Teams without a meeting, on a PC where a search for the hang-up button takes so long.
    fn without_a_meeting(search_takes: u64) -> Play {
        let mut play = Play::default();
        play.pc.search_takes = Duration::from_millis(search_takes);
        play.steps(&[
            "procs\t100",
            "window\t401\t100\tChat | Microsoft Teams",
            "begin",
        ]);
        play
    }

    #[test]
    fn a_window_without_a_meeting_is_left_alone_for_fifty_times_as_long_as_its_search_took() {
        let wait = |ms| search_again_after(Duration::from_millis(ms)).as_millis();
        // No sooner than after 3 seconds,
        assert_eq!([wait(0), wait(1), wait(35), wait(60)], [3000; 4]);
        // 50 times as long in between,
        assert_eq!(
            [wait(61), wait(100), wait(400), wait(599)],
            [3050, 5000, 20_000, 29_950]
        );
        // and no later than after 30.
        assert_eq!([wait(600), wait(601), wait(10_000)], [30_000; 3]);
        assert_eq!(search_again_after(Duration::MAX).as_millis(), 30_000);
    }

    #[test]
    fn a_window_without_a_meeting_is_searched_again_three_to_thirty_seconds_later() {
        // A pass is 400 ms, and the window is searched with the first pass after its time. The time counts from
        // each search, and by how long that one took.
        for (search_takes, passes) in [
            // 3 seconds, as for the windows of Teams that were measured (35 and 40 ms).
            (0, vec![0, 8, 16, 24]),
            (40, vec![0, 8, 16, 24]),
            // 5 and 20 seconds.
            (100, vec![0, 13, 26]),
            (400, vec![0, 50, 100]),
            // 30 seconds, as in the script.
            (600, vec![0, 75, 150]),
            (5000, vec![0, 75, 150]),
        ] {
            let mut play = without_a_meeting(search_takes);
            let searched = passes_with_a_search(&mut play, passes[passes.len() - 1] + 1);
            assert_eq!(searched, passes, "{search_takes} ms");
        }
        // A search that took longer makes the next one wait longer.
        let mut play = without_a_meeting(0);
        assert_eq!(passes_with_a_search(&mut play, 8), [0]);
        play.pc.search_takes = Duration::from_millis(100);
        assert_eq!(passes_with_a_search(&mut play, 30), [0, 13, 26]);
    }

    #[test]
    fn a_window_without_a_meeting_is_searched_at_once_when_it_is_new_or_renamed() {
        // However long it is left alone otherwise.
        for search_takes in [0, 600] {
            let mut play = without_a_meeting(search_takes);
            assert_eq!(play.step("pass"), ["search\t401", NOT_IN_A_MEETING]);
            assert!(play.step("pass").is_empty());
            play.step("title\t401\tCalendar | Microsoft Teams");
            assert_eq!(play.step("pass"), ["search\t401"]);
            play.step("title\t401\tCALENDAR | MICROSOFT TEAMS");
            assert!(play.step("pass").is_empty());
            play.step("window\t402\t100\tSettings");
            assert_eq!(play.step("pass"), ["search\t402"]);
            assert!(play.step("pass").is_empty());
        }
    }

    #[test]
    fn a_meeting_that_is_joined_in_a_window_that_was_searched_shows_three_seconds_later() {
        // The screen before a meeting is joined is the meeting's own window, and was searched without a hang-up
        // button. With the script's 30 seconds it took that long for nearly every meeting to show.
        let joined = |search_takes| {
            let mut play = Play::default();
            play.pc.search_takes = Duration::from_millis(search_takes);
            play.steps(&[
                "procs\t100",
                "window\t501\t100\tWeekly sync | Microsoft Teams",
                "element\t51\t501\tbutton\tprejoin-join-button\tei\tJoin now",
                "begin",
                "pass",
                "pass",
                "gone\t51",
                "element\t15\t501\tbutton\tmicrophone-button\tei\tUnmute mic",
                "element\t17\t501\tbutton\thangup-button\tei\tLeave",
            ]);
            (1..200)
                .find(|_| {
                    outs(&play.step("pass"))
                        .iter()
                        .any(|said| said.contains("\"inMeeting\":true"))
                })
                .unwrap()
        };
        // It was searched 800 ms before it was joined.
        assert_eq!(joined(0), 7);
        assert_eq!(joined(40), 7);
        assert_eq!(joined(600), 74);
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
    /// was asked for. `id` is the reaction's, or "-" for one that has only its name.
    fn a_reaction_is_pressed_that_comes_after(id: &str, ms: u64) -> bool {
        let mut play = usual_meeting();
        let did = play.steps(&[
            &format!("element\t21\t501\tbutton\t{id}\teih\tLike"),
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
            .filter(|&ms| a_reaction_is_pressed_that_comes_after("like-button", ms))
            .collect();
        let every_150_ms: Vec<u64> = (1..=17).map(|look| look * 150).collect();
        assert_eq!(looks, every_150_ms);
    }

    #[test]
    fn a_reaction_that_has_only_its_name_is_pressed_at_the_last_look_and_at_no_other() {
        // In a window that never has a reaction by its id. Before the last look the menu may not be there yet, and
        // what has such a name may be something else.
        let looks: Vec<u64> = (1..=3000)
            .filter(|&ms| a_reaction_is_pressed_that_comes_after("-", ms))
            .collect();
        assert_eq!(looks, [2550]);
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
    /// What is said is kept: in `said` until a test takes it from there, and in `all` for good. With a `clock` the
    /// time is the one it shows, and waiting only moves it on.
    struct Ours {
        pc: WindowsPc,
        pids: Vec<u32>,
        said: Vec<String>,
        all: Vec<String>,
        clock: Option<Duration>,
    }

    impl Pc for Ours {
        type Button = IUIAutomationElement;

        fn say(&mut self, line: &str) {
            self.said.push(line.into());
            self.all.push(line.into());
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
        fn has_hang_up(&mut self, window: isize) -> Result<(bool, Duration), Failure> {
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
        fn toggle(&mut self, button: &Self::Button) -> Option<Result<(), Failure>> {
            self.pc.toggle(button)
        }
        fn opened(&mut self, button: &Self::Button) -> Option<Result<Opened, Failure>> {
            self.pc.opened(button)
        }
        fn open(&mut self, button: &Self::Button, open: bool) -> Result<(), Failure> {
            self.pc.open(button, open)
        }
        fn choices(
            &mut self,
            window: isize,
        ) -> Result<Vec<(String, String, Self::Button)>, Failure> {
            self.pc.choices(window)
        }
        fn same(&mut self, one: &Self::Button, other: &Self::Button) -> bool {
            self.pc.same(one, other)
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

    /// A program that a test started. It is ended when the test is over, also a test that fails, and the folder that
    /// was made for it is deleted: the profile that Edge had, or where the script was.
    struct Started {
        program: std::process::Child,
        folder: Option<std::path::PathBuf>,
    }

    impl Drop for Started {
        fn drop(&mut self) {
            // It can have ended already.
            let _ = self.program.kill();
            let _ = self.program.wait();
            let Some(folder) = &self.folder else {
                return;
            };
            // Edge's other processes let go of the profile a moment later.
            for _ in 0..50 {
                if std::fs::remove_dir_all(folder).is_ok() || !folder.exists() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }

    /// A stand-in for a meeting, and the PC that sees only its windows. Teams shows its meeting with the same engine as
    /// Edge, so a page in Edge with buttons of Teams' ids and names looks the same to UI Automation:
    /// testdata/teams-stand-in.html, with `query` at the end of its address. It gets a profile of its own.
    fn stand_in(query: &str) -> (Started, Ours) {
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
                "--app=file:///{}{query}",
                page.to_str().unwrap().replace('\\', "/")
            ))
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--window-size=1200,300",
            ])
            // Without this Edge only begins to tell UI Automation about the page when it is first asked, and that
            // first search finds nothing.
            .arg("--force-renderer-accessibility")
            .spawn()
            .unwrap();
        let browser = Started {
            program,
            folder: Some(profile),
        };

        // SAFETY: a plain call.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let pc = Ours {
            pc: WindowsPc::new("msedge".into()).unwrap(),
            pids: vec![browser.program.id()],
            said: Vec::new(),
            all: Vec::new(),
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
            folder: None,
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

    /// The ids of what was clicked in the stand-in's page, in the order of the clicks: the page writes them down in
    /// the name of a button of its own. None while the page does not say.
    fn clicked(pc: &mut Ours, window: isize) -> Option<Vec<String>> {
        let (_, record, _) = pc
            .pc
            .choices(window)
            .ok()?
            .into_iter()
            .find(|(id, _, _)| id == "stand-in-record")?;
        let clicked = record.strip_prefix("Clicked:")?;
        Some(
            clicked
                .trim_end_matches('.')
                .split_whitespace()
                .map(String::from)
                .collect(),
        )
    }

    /// Something in the stand-in's window that is a button or a menu item, by its id.
    fn in_window(pc: &mut Ours, window: isize, id: &str) -> Option<IUIAutomationElement> {
        let choices = pc.pc.choices(window).ok()?;
        choices
            .into_iter()
            .find(|(its, _, _)| its == id)
            .map(|(_, _, choice)| choice)
    }

    /// Which of the three ways to press it a button takes: as a button, as a switch, by opening and closing it.
    fn ways(button: &IUIAutomationElement) -> [bool; 3] {
        [
            matches!(
                way::<IUIAutomationInvokePattern>(button, UIA_InvokePatternId),
                Ok(Some(_))
            ),
            matches!(
                way::<IUIAutomationTogglePattern>(button, UIA_TogglePatternId),
                Ok(Some(_))
            ),
            matches!(
                way::<IUIAutomationExpandCollapsePattern>(button, UIA_ExpandCollapsePatternId),
                Ok(Some(_))
            ),
        ]
    }

    const AS_A_BUTTON: [bool; 3] = [true, false, false];
    const AS_A_SWITCH: [bool; 3] = [false, true, false];
    const BY_OPENING: [bool; 3] = [false, false, true];

    /// Passes for so long, and hands back what the bridge said in that time.
    fn passes_for(
        bridge: &mut Bridge<IUIAutomationElement>,
        pc: &mut Ours,
        time: Duration,
    ) -> Vec<String> {
        let from = Instant::now();
        while from.elapsed() < time {
            bridge.pass(pc);
            thread::sleep(PASS_EVERY);
        }
        std::mem::take(&mut pc.said)
    }

    /// Passes until `is` is true of the PC. What the bridge said meanwhile stays in `pc.said`.
    fn passes_until(
        bridge: &mut Bridge<IUIAutomationElement>,
        pc: &mut Ours,
        what: &str,
        mut is: impl FnMut(&mut Ours) -> bool,
    ) {
        let from = Instant::now();
        while !is(pc) {
            assert!(from.elapsed() < Duration::from_secs(30), "{what}");
            bridge.pass(pc);
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// The line for the stand-in's meeting: its five names that are said, and whether the hand is up. The button for
    /// the hand is in the window when it has a name.
    fn stand_in_line(
        title: &str,
        [mic, cam, hand, share, chat]: [&str; 5],
        hand_raised: bool,
    ) -> String {
        let mut seen = seen(mic, cam, hand, share, chat);
        seen[Key::Leave as usize].0 = "Leave".into();
        meeting_line(&format!("{title} | Microsoft Teams"), &seen, hand_raised)
    }

    #[test]
    #[ignore = "opens a stand-in for a meeting in Microsoft Edge and a look-alike of it in PowerShell, and presses the stand-in's buttons. Keep off the keyboard and the mouse meanwhile"]
    fn teams_live_a_stand_in_meeting_is_read_and_its_buttons_are_pressed() {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        // SAFETY: a plain call.
        let in_front = || unsafe { GetForegroundWindow() }.0 as isize;
        const NAMES: [&str; 5] = ["Unmute mic", "Turn camera on", "", "Share", "Chat"];

        let (_browser, mut pc) = stand_in("");
        let mut bridge = Bridge::start(&mut pc);
        let found = until_said(&mut bridge, &mut pc, &["\"inMeeting\":true", "Unmute mic"]);
        // With the "&" of its title: the script says "Stand-in QA". The hand is not in the window, and can be
        // raised because the reactions menu can be opened.
        assert_eq!(found, stand_in_line("Stand-in Q&A", NAMES, false));
        assert!(found.contains("\"canToggleHand\":true,\"canReact\":true,"));
        let meeting = bridge.window.unwrap();
        // The page has its buttons as Teams was seen to have them: these are the ways each can be pressed.
        let takes = |bridge: &Bridge<IUIAutomationElement>| {
            bridge
                .buttons
                .clone()
                .map(|button| button.as_ref().map(ways))
        };
        assert_eq!(
            takes(&bridge),
            [
                Some(AS_A_BUTTON),
                Some(AS_A_BUTTON),
                None,
                Some(BY_OPENING),
                Some(BY_OPENING),
                Some(BY_OPENING),
                Some(AS_A_BUTTON),
            ]
        );

        // Another program's window comes in front of the meeting, and has the focus. It has a hang-up button and a
        // microphone of Teams' ids: were it Teams', it would be the meeting from the next look on.
        let (_other, look_alike) = look_alike(&mut pc);
        assert_eq!(
            pc.pc.has_hang_up(look_alike).map(|(found, _)| found),
            Ok(true)
        );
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

        // The microphone and the camera are pressed as buttons.
        for (line, said) in [
            ("mute", "\"isMuted\":false"),
            // The stand-in makes its buttons anew at this press: the ones the bridge has are gone, and it finds the
            // new ones.
            ("video", "\"isVideoOn\":true"),
            ("MUTE", "\"isMuted\":true"),
            ("react", "command \\u0027react\\u0027 failed"),
        ] {
            bridge.line(&mut pc, line);
            until_said(&mut bridge, &mut pc, &[said]);
        }

        // Chat can only be opened and closed. Nothing in its name says which it is: the page shows a button of its
        // own while it is open.
        let chat_is = |pc: &mut Ours, is: Opened| {
            in_window(pc, meeting, "chat-button")
                .is_some_and(|chat| pc.pc.opened(&chat) == Some(Ok(is)))
        };
        assert!(chat_is(&mut pc, Opened::Collapsed));
        bridge.line(&mut pc, "chat");
        passes_until(&mut bridge, &mut pc, "chat did not open", |pc| {
            in_window(pc, meeting, "stand-in-send").is_some() && chat_is(pc, Opened::Expanded)
        });
        bridge.line(&mut pc, "chat");
        passes_until(&mut bridge, &mut pc, "chat did not close", |pc| {
            in_window(pc, meeting, "stand-in-send").is_none() && chat_is(pc, Opened::Collapsed)
        });
        assert!(pc.said.is_empty(), "{:?}", pc.said);

        // A reaction: the menu is opened, which can only be opened and closed too, and the reaction is found in it
        // by its id. "Love" is not named "Heart". While the menu is open, and for a moment after, the window has no
        // hang-up button: nothing is said of that.
        for (line, id) in [
            ("react like", "like-button"),
            ("react love", "heart-button"),
        ] {
            let before = clicked(&mut pc, meeting).unwrap();
            bridge.line(&mut pc, line);
            assert_eq!(
                clicked(&mut pc, meeting).unwrap()[before.len()..],
                ["reaction-menu-button", id]
            );
            assert_eq!(
                pc.pc.has_hang_up(meeting).map(|(found, _)| found),
                Ok(false)
            );
            let said = passes_for(&mut bridge, &mut pc, Duration::from_secs(3));
            assert!(said.is_empty(), "{said:?}");
            assert_eq!(pc.pc.has_hang_up(meeting).map(|(found, _)| found), Ok(true));
        }

        // The hand is in the reactions menu. What the bridge pressed is all that says whether it is up.
        for raised in [true, false] {
            let before = clicked(&mut pc, meeting).unwrap();
            bridge.line(&mut pc, "hand");
            assert_eq!(
                clicked(&mut pc, meeting).unwrap()[before.len()..],
                ["reaction-menu-button", "raisehands-button"]
            );
            let said = until_said(&mut bridge, &mut pc, &["\"isHandRaised\""]);
            assert_eq!(
                said,
                stand_in_line(
                    "Stand-in Q&A",
                    ["Unmute mic", "Turn camera off", "", "Share", "Chat"],
                    raised
                )
            );
        }

        // The menu is open already, as when it was opened in Teams itself: a reaction and the hand are pressed in
        // it without the React button, which is not in the window then.
        for (line, id) in [
            ("react applause", "applause-button"),
            ("hand", "raisehands-button"),
        ] {
            let react = in_window(&mut pc, meeting, "reaction-menu-button").unwrap();
            assert_eq!(press_it(&mut pc.pc, &react), Ok(()));
            passes_until(
                &mut bridge,
                &mut pc,
                "the reactions menu did not open",
                |pc| in_window(pc, meeting, id).is_some(),
            );
            assert!(in_window(&mut pc, meeting, "reaction-menu-button").is_none());
            let before = clicked(&mut pc, meeting).unwrap();
            bridge.line(&mut pc, line);
            assert_eq!(clicked(&mut pc, meeting).unwrap()[before.len()..], [id]);
            passes_until(
                &mut bridge,
                &mut pc,
                "the toolbar did not come back",
                |pc| in_window(pc, meeting, "reaction-menu-button").is_some(),
            );
        }
        // All that was said meanwhile is that the hand is up.
        assert_eq!(
            passes_for(&mut bridge, &mut pc, Duration::from_secs(1)),
            [stand_in_line(
                "Stand-in Q&A",
                ["Unmute mic", "Turn camera off", "", "Share", "Chat"],
                true
            )]
        );

        // The share tray: while it is open the window has none of the seven buttons, and stays the meeting.
        for last in [false, true] {
            bridge.line(&mut pc, "share");
            passes_until(&mut bridge, &mut pc, "the share tray did not open", |pc| {
                in_window(pc, meeting, "stand-in-screen").is_some()
            });
            let said = passes_for(&mut bridge, &mut pc, Duration::from_secs(3));
            assert!(said.is_empty(), "{said:?}");
            assert_eq!(bridge.window, Some(meeting));
            assert_eq!(
                pc.pc.has_hang_up(meeting).map(|(found, _)| found),
                Ok(false)
            );
            // A press of a button that is not there fails, and says so.
            bridge.line(&mut pc, "mute");
            assert_eq!(
                std::mem::take(&mut pc.said),
                [log_line("no 'mute' button in the meeting window")]
            );
            // The screen is chosen in the tray, as the user does it: the toolbar is back, and says that the screen
            // is shared.
            let screen = in_window(&mut pc, meeting, "stand-in-screen").unwrap();
            assert_eq!(press_it(&mut pc.pc, &screen), Ok(()));
            until_said(
                &mut bridge,
                &mut pc,
                &["\"isSharing\":true", "Stop sharing"],
            );
            // While the screen is shared, the hang-up button can only be opened and closed.
            assert_eq!(takes(&bridge)[Key::Leave as usize], Some(BY_OPENING));
            if !last {
                // "Stop sharing" is the share button, pressed by opening it.
                bridge.line(&mut pc, "share");
                until_said(&mut bridge, &mut pc, &["\"isSharing\":false"]);
                // The hang-up button is a plain button again, a moment after that was said.
                passes_until(&mut bridge, &mut pc, "the hang-up button", |pc| {
                    in_window(pc, meeting, HANG_UP_ID).map(|leave| ways(&leave))
                        == Some(AS_A_BUTTON)
                });
            }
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
            Ok("Stand-in Q&A | Microsoft Teams")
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
        // From when the meeting was found, "not in a meeting" was said once: now.
        let not_in_a_meeting = pc
            .all
            .iter()
            .skip_while(|said| !said.contains("\"inMeeting\":true"))
            .filter(|said| *said == NOT_IN_MEETING);
        assert_eq!(not_in_a_meeting.count(), 1, "{:?}", pc.all);
        // And these were all the clicks in the page, in this order. None was on one of the buttons that are not the
        // bridge's: Settings and more, the audio and video options, People, Copilot, Meeting controls, More and
        // More options. And none was on the "Like" or the "Love" of a message, which are in the window before the
        // reactions menu shows. (Two of the presses of React are the test's own.)
        assert_eq!(
            clicked(&mut pc, meeting).unwrap(),
            [
                "microphone-button",
                "video-button",
                "microphone-button",
                "chat-button",
                "chat-button",
                "reaction-menu-button",
                "like-button",
                "reaction-menu-button",
                "heart-button",
                "reaction-menu-button",
                "raisehands-button",
                "reaction-menu-button",
                "raisehands-button",
                "reaction-menu-button",
                "applause-button",
                "reaction-menu-button",
                "raisehands-button",
                "share-button",
                "stand-in-screen",
                "share-button",
                "share-button",
                "stand-in-screen",
                "hangup-button",
            ]
        );
    }

    #[test]
    #[ignore = "opens a stand-in for a meeting as Teams had it before in Microsoft Edge, and presses its buttons"]
    fn teams_live_a_hand_in_the_toolbar_is_pressed_as_a_switch_and_a_disabled_button_is_not() {
        let (_browser, mut pc) = stand_in("?older");
        let mut bridge = Bridge::start(&mut pc);
        let found = until_said(&mut bridge, &mut pc, &["\"inMeeting\":true", "Unmute mic"]);
        let mut seen = seen("Unmute mic", "Turn camera on", "Raise", "Share", "Chat");
        seen[Key::Leave as usize].0 = "Leave".into();
        seen[Key::Share as usize].1 = false;
        seen[Key::Chat as usize].1 = false;
        assert_eq!(found, line_of("Stand-in Q&A | Microsoft Teams", &seen));
        let meeting = bridge.window.unwrap();
        // The hand is a button of the window here, and a switch to UI Automation. Share is a plain button.
        let takes = |key: Key| bridge.buttons[key as usize].as_ref().map(ways);
        assert_eq!(takes(Key::Hand), Some(AS_A_SWITCH));
        assert_eq!(takes(Key::Share), Some(AS_A_BUTTON));
        assert_eq!(takes(Key::Chat), Some(BY_OPENING));
        for (line, said) in [
            // Its name says whether it is up.
            ("hand", "\"isHandRaised\":true"),
            ("mute", "\"isMuted\":false"),
            ("HAND", "\"isHandRaised\":false"),
            // A disabled button takes no press in the one way it has.
            (
                "share",
                "couldn\\u0027t press \\u0027share\\u0027: The operation is not allowed on a nonenabled element.\"",
            ),
            // Nor does a disabled one that can only be opened. Of that one Edge says that it is not there any more
            // ("The target element corresponds to UI that is no longer available"): the words are Edge's to choose.
            ("chat", "couldn\\u0027t press \\u0027chat\\u0027: "),
        ] {
            bridge.line(&mut pc, line);
            until_said(&mut bridge, &mut pc, &[said]);
        }
        assert_eq!(
            clicked(&mut pc, meeting).unwrap(),
            [
                "raisehands-button",
                "microphone-button",
                "raisehands-button"
            ]
        );
        // The reactions have no ids here, only their names. The "Like" of a message is in the window before the menu
        // is asked for, and comes first in it: the one that comes with the menu is pressed, at the last look.
        let from = Instant::now();
        bridge.line(&mut pc, "react like");
        assert!(from.elapsed() >= MENU_WAIT);
        assert_eq!(
            clicked(&mut pc, meeting).unwrap()[3..],
            ["reaction-menu-button", "older-like"]
        );
    }

    #[test]
    #[ignore = "opens a stand-in for a meeting as Teams had it before in Microsoft Edge, and has the script press a reaction in it"]
    fn teams_live_the_script_finds_a_reaction_by_its_name_and_not_the_like_of_a_message() {
        use std::io::Write;

        let (browser, mut pc) = stand_in("?older");
        let (_script, mut stdin, lines) = script_for(browser.program.id());
        loop {
            let line = lines
                .recv_timeout(Duration::from_secs(60))
                .expect("the script did not find the meeting");
            if line.contains("\"inMeeting\":true") {
                break;
            }
        }
        let meeting = pc.windows()[0];
        assert_eq!(clicked(&mut pc, meeting).unwrap(), [] as [&str; 0]);
        // As for the bridge: the "Like" of a message was there before, the one of the menu is pressed.
        writeln!(stdin, "react like").unwrap();
        let from = Instant::now();
        loop {
            let clicked = clicked(&mut pc, meeting).unwrap_or_default();
            if clicked.len() >= 2 {
                assert_eq!(clicked, ["reaction-menu-button", "older-like"]);
                break;
            }
            assert!(
                from.elapsed() < Duration::from_secs(30),
                "the script pressed {clicked:?}"
            );
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// teams-uia.ps1 as the helper runs it, but for the one place where it asks for the processes called ms-teams:
    /// there it is given the stand-in's. What it says comes line by line.
    fn script_for(pid: u32) -> (Started, std::process::ChildStdin, mpsc::Receiver<String>) {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;

        const TEAMS: &str = "(Get-Process ms-teams -ErrorAction SilentlyContinue).Id";
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../teams-edge/helper/teams-uia.ps1");
        let source = std::fs::read_to_string(source).unwrap();
        assert_eq!(source.matches(TEAMS).count(), 1);
        let folder =
            std::env::temp_dir().join(format!("edge-native-teams-script-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let script = folder.join("teams-uia.ps1");
        std::fs::write(&script, source.replace(TEAMS, &pid.to_string())).unwrap();
        let mut program = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // CREATE_NO_WINDOW: it comes without a console.
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap();
        let stdin = program.stdin.take().unwrap();
        let stdout = io::BufReader::new(program.stdout.take().unwrap());
        let (to_test, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                if to_test.send(line).is_err() {
                    break;
                }
            }
        });
        let program = Started {
            program,
            folder: Some(folder),
        };
        (program, stdin, lines)
    }

    #[test]
    #[ignore = "opens a stand-in for a meeting in Microsoft Edge and has the script press its buttons, for three minutes"]
    fn teams_live_the_script_presses_the_stand_ins_buttons_too() {
        use std::io::Write;

        let (browser, mut pc) = stand_in("");
        let (_script, mut stdin, lines) = script_for(browser.program.id());
        let mut heard: Vec<String> = Vec::new();
        // Waits for a line of the script with all of `parts` in it.
        let mut hear = |parts: &[&str]| -> String {
            let from = Instant::now();
            loop {
                let wait = Duration::from_secs(60).saturating_sub(from.elapsed());
                let line = lines
                    .recv_timeout(wait)
                    .unwrap_or_else(|_| panic!("the script did not say {parts:?}, but {heard:?}"));
                heard.push(line.clone());
                if parts.iter().all(|part| line.contains(part)) {
                    return line;
                }
            }
        };
        let mut tell = |line: &str| writeln!(stdin, "{line}").unwrap();
        // Waits until this is true of the stand-in's window.
        let until = |pc: &mut Ours, what: &str, is: &dyn Fn(&mut Ours) -> bool| {
            let from = Instant::now();
            while !is(pc) {
                assert!(from.elapsed() < Duration::from_secs(30), "{what}");
                thread::sleep(Duration::from_millis(100));
            }
        };
        const IN_A_MEETING: &str = "\"inMeeting\":true";

        // Without the "&" of the title, which the script is not handed.
        let found = hear(&[IN_A_MEETING, "Unmute mic"]);
        assert_eq!(
            found,
            stand_in_line(
                "Stand-in QA",
                ["Unmute mic", "Turn camera on", "", "Share", "Chat"],
                false
            )
        );
        let meeting = pc.windows()[0];
        assert_eq!(clicked(&mut pc, meeting).unwrap(), [] as [&str; 0]);

        // Chat is opened and closed.
        tell("chat");
        until(&mut pc, "chat did not open", &|pc| {
            in_window(pc, meeting, "stand-in-send").is_some()
        });
        let chat = in_window(&mut pc, meeting, "chat-button").unwrap();
        until(&mut pc, "chat is not said to be open", &|pc| {
            pc.pc.opened(&chat) == Some(Ok(Opened::Expanded))
        });
        tell("chat");
        until(&mut pc, "chat did not close", &|pc| {
            in_window(pc, meeting, "stand-in-send").is_none()
                && pc.pc.opened(&chat) == Some(Ok(Opened::Collapsed))
        });

        // A reaction by its id, and the hand in the reactions menu. While that menu is open the window has no
        // hang-up button, and the script says that there is no meeting: until it searches the window again, 30
        // seconds later.
        for (line, id) in [
            ("react love", "heart-button"),
            ("hand", "raisehands-button"),
        ] {
            let before = clicked(&mut pc, meeting).unwrap();
            tell(line);
            until(&mut pc, line, &|pc| {
                clicked(pc, meeting)
                    .is_some_and(|clicked| clicked[before.len()..] == ["reaction-menu-button", id])
            });
            hear(&[NOT_IN_MEETING]);
            // It can't read the hand, and says it is down.
            let back = hear(&[IN_A_MEETING]);
            assert_eq!(
                back,
                stand_in_line(
                    "Stand-in QA",
                    ["Unmute mic", "Turn camera on", "", "Share", "Chat"],
                    false
                )
            );
        }

        // The share tray is opened, and the same happens.
        for last in [false, true] {
            tell("share");
            until(&mut pc, "the share tray did not open", &|pc| {
                in_window(pc, meeting, "stand-in-screen").is_some()
            });
            hear(&[NOT_IN_MEETING]);
            let screen = in_window(&mut pc, meeting, "stand-in-screen").unwrap();
            assert_eq!(press_it(&mut pc.pc, &screen), Ok(()));
            hear(&[IN_A_MEETING, "\"isSharing\":true", "Stop sharing"]);
            if !last {
                // "Stop sharing" is the share button, pressed by opening it.
                tell("share");
                hear(&[IN_A_MEETING, "\"isSharing\":false"]);
            }
        }

        // While the screen is shared, the hang-up button can only be opened and closed.
        let leave = in_window(&mut pc, meeting, HANG_UP_ID).unwrap();
        assert_eq!(ways(&leave), BY_OPENING);
        tell("leave");
        hear(&[NOT_IN_MEETING]);
        until(&mut pc, "the stand-in was not left", &|pc| {
            pc.pc.title(meeting).as_deref() == Ok("Call ended | Microsoft Teams")
        });
        // The script's lines that say a failure: there was none.
        let logged: Vec<&String> = heard
            .iter()
            .filter(|line| line.contains("\"log\""))
            .collect();
        assert_eq!(logged, [&log_line(STARTED)]);
        assert_eq!(
            clicked(&mut pc, meeting).unwrap(),
            [
                "chat-button",
                "chat-button",
                "reaction-menu-button",
                "heart-button",
                "reaction-menu-button",
                "raisehands-button",
                "share-button",
                "stand-in-screen",
                "share-button",
                "share-button",
                "stand-in-screen",
                "hangup-button",
            ]
        );
    }

    #[test]
    #[ignore = "opens a window of Microsoft Edge with a stand-in for a meeting, and ends that Edge"]
    fn teams_live_a_meeting_window_that_closes_is_gone_with_the_next_pass() {
        let (mut browser, mut pc) = stand_in("");
        let mut bridge = Bridge::start(&mut pc);
        until_said(&mut bridge, &mut pc, &["\"inMeeting\":true", "Unmute mic"]);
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
        let (_browser, mut pc) = stand_in("");
        let mut bridge = Bridge::start(&mut pc);
        until_said(&mut bridge, &mut pc, &["\"inMeeting\":true", "Unmute mic"]);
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
