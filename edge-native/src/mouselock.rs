// edge-native mouselock [--width <N>] [--height <N>]
// Keeps the mouse off the Edge while touch still works, like edge-dashboard/mouse-lock.ps1. Started and kept running
// by mouse-lock.js.
// A low-level mouse hook drops mouse moves that would land on the Edge. Touch and pen taps come through as mouse
// input with MI_WP_SIGNATURE (0xFF515700) in dwExtraInfo, so those pass. After a tap the cursor sits on the Edge;
// the next real mouse move puts it back where it was.
// stdout:
//   Edge at <left>,<top> to <right>,<bottom> | Edge not found    at the start, and again when it changes
//
// Three threads:
//   hook     the thread that calls run(). Windows asks it about every mouse event before anyone else gets it, and the
//            mouse waits for the answer, so nothing slow may happen here. It looks at the screens every 5 seconds.
//   lines    writes what the hook thread has to say after the start: a pipe that nobody empties holds up this thread,
//            not the mouse
//   stdin    waits for stdin to close
//
// Unlike the script: it also ends by itself when stdin closes, like the other bridges. (Node ends both with the dashboard.)

use std::cell::Cell;
use std::io::{self, Read};
use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;

use windows::core::BOOL;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITOR_FROM_FLAGS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetMessageW, SetCursorPos, SetTimer, SetWindowsHookExW, MSG,
    MSLLHOOKSTRUCT, WH_MOUSE_LL,
};

use crate::failure::Failure;
use crate::write_line;

const WM_TIMER: u32 = 0x0113;
const WM_MOUSEMOVE: u32 = 0x0200;
/// The displays are looked at again this often.
const SCREENS_EVERY_MS: u32 = 5000;
/// What Windows puts in dwExtraInfo of mouse input made from touch or a pen. The last byte says which.
const TOUCH_MASK: u32 = 0xFFFF_FF00;
const TOUCH_SIGNATURE: u32 = 0xFF51_5700;
/// The largest --width and --height.
const MAX_SIDE: i32 = 65535;

/// The size of the screen to keep the mouse off, in real pixels.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

/// The Edge's own size.
const EDGE: Size = Size {
    width: 2560,
    height: 720,
};

/// Parses the arguments after `mouselock`. Pure: no call to Windows.
pub fn parse_args<I: Iterator<Item = String>>(mut args: I) -> Result<Size, String> {
    let (mut width, mut height) = (None, None);
    while let Some(arg) = args.next() {
        let side = match arg.as_str() {
            "--width" => &mut width,
            "--height" => &mut height,
            other => return Err(format!("unexpected argument \"{other}\" after mouselock")),
        };
        if side.is_some() {
            return Err(format!("{arg} was given twice"));
        }
        let Some(value) = args.next() else {
            return Err(format!("{arg} needs a number of pixels"));
        };
        *side = Some(parse_side(&arg, &value)?);
    }
    Ok(Size {
        width: width.unwrap_or(EDGE.width),
        height: height.unwrap_or(EDGE.height),
    })
}

fn parse_side(name: &str, value: &str) -> Result<i32, String> {
    // Digits only: i32::from_str would also take a leading "+".
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{name} \"{value}\" is not a whole number"));
    }
    match value.parse::<i32>() {
        Ok(side @ 1..=MAX_SIDE) => Ok(side),
        _ => Err(format!("{name} {value} is out of range (1-{MAX_SIDE})")),
    }
}

// ---------- what to do with a mouse move ----------

#[derive(Debug, PartialEq, Clone, Copy, Default)]
pub struct Point {
    x: i32,
    y: i32,
}

/// A screen's area. Its right and bottom are the first pixels that are not on it.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    fn contains(&self, p: Point) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }

    pub fn is_sized(&self, size: Size) -> bool {
        self.right.wrapping_sub(self.left) == size.width
            && self.bottom.wrapping_sub(self.top) == size.height
    }

    /// The point on this screen that is closest to `p`.
    fn clamp(&self, p: Point) -> Point {
        Point {
            x: p.x.min(self.right.wrapping_sub(1)).max(self.left),
            y: p.y.min(self.bottom.wrapping_sub(1)).max(self.top),
        }
    }

    fn centre(&self) -> Point {
        Point {
            x: self.left.wrapping_add(self.right) / 2,
            y: self.top.wrapping_add(self.bottom) / 2,
        }
    }
}

/// The screens and the mouse cursor, only to be looked at. The real ones are WindowsScreens; the tests have their
/// own. A screen is the number Windows knows it by (its HMONITOR). The sleep cover (sleep.rs) finds the Edge with it too.
pub trait Screens {
    /// Every screen, in the order Windows lists them.
    fn all(&self) -> Vec<isize>;
    /// A screen's area. None when Windows can't tell, as for one that was just unplugged.
    fn area(&self, screen: isize) -> Option<Rect>;
    /// The screen a point is on. None when it is off every screen.
    fn at(&self, p: Point) -> Option<isize>;
    /// The screen closest to a point, which is where Windows puts a cursor that is moved there.
    fn nearest(&self, p: Point) -> isize;
    /// The main screen: the one at 0,0.
    fn primary(&self) -> isize;
    fn cursor(&self) -> Point;
}

/// What is to become of a mouse event.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Verdict {
    /// It goes on to whoever is next.
    Pass,
    /// Nobody gets it, and the cursor is put somewhere else, or stays where it is.
    Drop { cursor_to: Option<Point> },
}

/// The screen that the mouse is kept off.
#[derive(Debug, PartialEq, Clone, Copy)]
struct Edge {
    screen: isize,
    area: Rect,
}

/// All that the mouse lock knows from one mouse event to the next.
#[derive(Debug, PartialEq, Clone, Copy)]
struct Lock {
    size: Size,
    edge: Option<Edge>,
    /// Where the mouse last was off the Edge.
    last_outside: Option<Point>,
}

impl Lock {
    const fn new(size: Size) -> Self {
        Self {
            size,
            edge: None,
            last_outside: None,
        }
    }

    /// The first look at the screens and the cursor. Returns the line about it.
    fn start(&mut self, screens: &impl Screens) -> String {
        let changed = self.find_edge(screens);
        let cursor = screens.cursor();
        if !self.on_edge(cursor) {
            self.last_outside = Some(cursor);
        }
        changed.unwrap_or_else(|| self.edge_line())
    }

    /// Looks for the Edge among the screens. Returns the line about it when it came, went or moved.
    fn find_edge(&mut self, screens: &impl Screens) -> Option<String> {
        let area_before = self.edge.map(|edge| edge.area);
        // Of several screens of this size, the last one listed.
        self.edge = screens
            .all()
            .into_iter()
            .filter_map(|screen| {
                let area = screens.area(screen)?;
                area.is_sized(self.size).then_some(Edge { screen, area })
            })
            .last();
        (self.edge.map(|edge| edge.area) != area_before).then(|| self.edge_line())
    }

    fn edge_line(&self) -> String {
        match self.edge {
            Some(Edge { area, .. }) => format!(
                "Edge at {},{} to {},{}",
                area.left, area.top, area.right, area.bottom
            ),
            None => "Edge not found".into(),
        }
    }

    fn on_edge(&self, p: Point) -> bool {
        self.edge.is_some_and(|edge| edge.area.contains(p))
    }

    /// Where the cursor would really end up: Windows puts a point off every screen on the nearest one, which can be
    /// the Edge (just left of it, for one).
    fn lands_on_edge(&self, screens: &impl Screens, p: Point) -> bool {
        self.on_edge(p)
            || self
                .edge
                .is_some_and(|edge| screens.nearest(p) == edge.screen)
    }

    /// Whether a mouse event is one to decide on: only moves are, and only while there is an Edge. Windows wants
    /// every event with a code below 0 passed on without a look at it.
    fn watches(&self, code: i32, message: usize) -> bool {
        code >= 0 && message == WM_MOUSEMOVE as usize && self.edge.is_some()
    }

    /// Decides on a move to `to`. `extra` is the event's dwExtraInfo.
    fn moved(&mut self, screens: &impl Screens, to: Point, extra: usize) -> Verdict {
        if is_touch(extra) {
            return Verdict::Pass;
        }
        let cursor = screens.cursor();
        // Aimed off every screen: Windows would put the cursor on a screen of its own choosing, which can be the
        // Edge. Keep it on the screen it is on instead.
        if !self.on_edge(cursor) && screens.at(to).is_none() {
            if let Some(area) = screens.area(screens.nearest(cursor)) {
                let kept = area.clamp(to);
                self.last_outside = Some(kept);
                return Verdict::Drop {
                    cursor_to: Some(kept),
                };
            }
        }
        if self.lands_on_edge(screens, to) {
            // A tap left the cursor on the Edge: send it back to where the mouse last was. If it was never seen off
            // the Edge (the lock started with it there), use the main screen's centre, or it would be stuck on the
            // Edge with every move dropped.
            let cursor_to = self.on_edge(cursor).then(|| {
                *self.last_outside.get_or_insert_with(|| {
                    screens
                        .area(screens.primary())
                        .map_or(Point::default(), |area| area.centre())
                })
            });
            return Verdict::Drop { cursor_to };
        }
        self.last_outside = Some(to);
        Verdict::Pass
    }
}

/// Whether a mouse event was made from touch or a pen. Only the low half of dwExtraInfo counts.
fn is_touch(extra: usize) -> bool {
    extra as u32 & TOUCH_MASK == TOUCH_SIGNATURE
}

// ---------- Windows ----------

pub struct WindowsScreens;

fn screen_from(p: Point, otherwise: MONITOR_FROM_FLAGS) -> isize {
    // SAFETY: a plain call.
    unsafe { MonitorFromPoint(POINT { x: p.x, y: p.y }, otherwise) }.0 as isize
}

/// Windows calls this for every screen. `screens` is the list that EnumDisplayMonitors was given.
unsafe extern "system" fn screen_listed(
    screen: HMONITOR,
    _: HDC,
    _: *mut RECT,
    screens: LPARAM,
) -> BOOL {
    // SAFETY: it points to the Vec in WindowsScreens::all, which waits for the last of these calls.
    unsafe { &mut *(screens.0 as *mut Vec<isize>) }.push(screen.0 as isize);
    true.into()
}

impl Screens for WindowsScreens {
    fn all(&self) -> Vec<isize> {
        let mut screens: Vec<isize> = Vec::new();
        // SAFETY: the calls back are made before this returns, so the list outlives them, and nothing else uses it
        // in the meantime. A list that Windows cuts short is used as it is.
        let _ = unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(screen_listed),
                LPARAM(&raw mut screens as isize),
            )
        };
        screens
    }

    fn area(&self, screen: isize) -> Option<Rect> {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a plain call; the MONITORINFO says how large it is. A screen that is gone is refused.
        let found = unsafe { GetMonitorInfoW(HMONITOR(screen as *mut _), &mut info) };
        let area = info.rcMonitor;
        found.as_bool().then_some(Rect {
            left: area.left,
            top: area.top,
            right: area.right,
            bottom: area.bottom,
        })
    }

    fn at(&self, p: Point) -> Option<isize> {
        Some(screen_from(p, MONITOR_DEFAULTTONULL)).filter(|screen| *screen != 0)
    }

    fn nearest(&self, p: Point) -> isize {
        screen_from(p, MONITOR_DEFAULTTONEAREST)
    }

    fn primary(&self) -> isize {
        screen_from(Point::default(), MONITOR_DEFAULTTOPRIMARY)
    }

    fn cursor(&self) -> Point {
        let mut p = POINT::default();
        // SAFETY: the POINT is ours to be written to. It stays 0,0 when Windows won't tell, as in the script.
        let _ = unsafe { GetCursorPos(&mut p) };
        Point { x: p.x, y: p.y }
    }
}

thread_local! {
    /// The hook thread's. A Cell, which can't be found in use: a panic in the hook would end the process.
    static LOCK: Cell<Lock> = const { Cell::new(Lock::new(EDGE)) };
}

/// Windows calls this, on the thread that set the hook, for every mouse event, and waits for the answer before the
/// event goes anywhere.
unsafe extern "system" fn mouse_event(code: i32, message: WPARAM, event: LPARAM) -> LRESULT {
    let mut lock = LOCK.get();
    if lock.watches(code, message.0) {
        // SAFETY: with a code of 0 or more, that is what a WH_MOUSE_LL hook is given, for as long as the call lasts.
        let MSLLHOOKSTRUCT {
            pt, dwExtraInfo, ..
        } = unsafe { *(event.0 as *const MSLLHOOKSTRUCT) };
        let verdict = lock.moved(&WindowsScreens, Point { x: pt.x, y: pt.y }, dwExtraInfo);
        LOCK.set(lock);
        if let Verdict::Drop { cursor_to } = verdict {
            if let Some(Point { x, y }) = cursor_to {
                // SAFETY: a plain call. It makes no mouse event, so it does not come back here.
                let _ = unsafe { SetCursorPos(x, y) };
            }
            return LRESULT(1);
        }
    }
    // SAFETY: the event is passed on just as it came.
    unsafe { CallNextHookEx(None, code, message, event) }
}

/// Sets the hook for every mouse event on this desktop. It stays for as long as the process does, and calls back on
/// this thread, from inside GetMessageW.
fn set_hook() -> Result<(), Failure> {
    // SAFETY: plain calls. The function that is called back is there for as long as the process is.
    unsafe {
        let module = GetModuleHandleW(None)?;
        SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_event), Some(HINSTANCE(module.0)), 0)?;
    }
    Ok(())
}

/// Returns when stdin closes. What comes in is not looked at.
fn wait_for_close(mut stdin: impl Read) {
    let mut ignored = [0u8; 256];
    loop {
        match stdin.read(&mut ignored) {
            Ok(0) => return,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// Keeps the mouse off the Edge until stdin closes.
pub fn run(size: Size) -> ExitCode {
    let could_not_start = |why: &str| {
        write_line(
            io::stderr(),
            &format!("edge-native: mouselock could not start: {why}"),
        );
        ExitCode::from(1)
    };
    // Real pixels, before the first coordinate is read. Older Windows does not have it, and goes without.
    // SAFETY: a plain call.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let mut lock = Lock::new(size);
    // Written here, before the hook is there to be held up by it.
    write_line(io::stdout(), &lock.start(&WindowsScreens));
    LOCK.set(lock);

    let (lines, to_write) = mpsc::channel::<String>();
    type Work = Box<dyn FnOnce() + Send>;
    let threads: [(&str, Work); 2] = [
        (
            "lines",
            Box::new(move || {
                for line in to_write {
                    write_line(io::stdout(), &line);
                }
            }),
        ),
        (
            "stdin",
            Box::new(|| {
                wait_for_close(io::stdin().lock());
                // Windows takes the hook away with the process.
                std::process::exit(0);
            }),
        ),
    ];
    for (name, work) in threads {
        if let Err(error) = thread::Builder::new().name(name.into()).spawn(work) {
            return could_not_start(&error.to_string());
        }
    }

    if let Err(Failure(why)) = set_hook() {
        return could_not_start(&format!("Windows refused the mouse hook: {why}"));
    }
    // SAFETY: plain calls; the MSG is ours to be written to.
    unsafe {
        SetTimer(None, 0, SCREENS_EVERY_MS, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.message == WM_TIMER {
                let mut lock = LOCK.get();
                let changed = lock.find_edge(&WindowsScreens);
                LOCK.set(lock);
                if let Some(line) = changed {
                    // Never waits, and the thread that takes it stays as long as the process does.
                    let _ = lines.send(line);
                }
            }
        }
    }
    write_line(
        io::stderr(),
        "edge-native: mouselock stopped: Windows' message loop ended",
    );
    ExitCode::from(1)
}

// ---------- tests ----------
// No test sets a hook or moves the cursor: the screens are made up. testdata/mouselock-golden.txt is what the script
// itself did on the same made-up screens: tools/mouselock-golden.ps1 runs the script's own code to write it.

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = include_str!("../testdata/mouselock-golden.txt");
    const MOUSE: usize = 0;
    const TOUCH: usize = 0xFF51_5780;

    fn point(x: i32, y: i32) -> Point {
        Point { x, y }
    }

    fn area(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Made-up screens: tools/mouselock-golden.ps1, class Fake.
    #[derive(Default)]
    struct Desk {
        /// Number, area, and whether Windows can tell the area.
        screens: Vec<(isize, Rect, bool)>,
        cursor: Point,
    }

    impl Desk {
        fn new(screens: &[Rect], cursor: Point) -> Self {
            Self {
                screens: (1..)
                    .zip(screens)
                    .map(|(number, area)| (number, *area, true))
                    .collect(),
                cursor,
            }
        }

        fn closest(&self, p: Point) -> &(isize, Rect, bool) {
            self.screens
                .iter()
                .min_by_key(|(_, area, _)| {
                    let on = area.clamp(p);
                    let (dx, dy) = (p.x as i64 - on.x as i64, p.y as i64 - on.y as i64);
                    dx * dx + dy * dy
                })
                .unwrap()
        }

        /// Moves the cursor as Windows does: to the closest point that is on a screen.
        fn put_cursor(&mut self, p: Point) {
            self.cursor = self.closest(p).1.clamp(p);
        }

        /// One mouse event, as it goes through the hook, and what becomes of the cursor.
        fn event(
            &mut self,
            lock: &mut Lock,
            (code, message): (i32, usize),
            to: Point,
            extra: usize,
        ) -> Verdict {
            let verdict = if lock.watches(code, message) {
                lock.moved(self, to, extra)
            } else {
                Verdict::Pass
            };
            match verdict {
                Verdict::Pass => self.put_cursor(to),
                Verdict::Drop {
                    cursor_to: Some(to),
                } => self.put_cursor(to),
                Verdict::Drop { cursor_to: None } => {}
            }
            verdict
        }

        fn moves(&mut self, lock: &mut Lock, to: Point) -> Verdict {
            self.event(lock, (0, WM_MOUSEMOVE as usize), to, MOUSE)
        }

        fn taps(&mut self, lock: &mut Lock, at: Point) -> Verdict {
            self.event(lock, (0, WM_MOUSEMOVE as usize), at, TOUCH)
        }
    }

    impl Screens for Desk {
        fn all(&self) -> Vec<isize> {
            self.screens.iter().map(|(number, ..)| *number).collect()
        }
        fn area(&self, screen: isize) -> Option<Rect> {
            let (_, area, told) = self.screens.iter().find(|(number, ..)| *number == screen)?;
            told.then_some(*area)
        }
        fn at(&self, p: Point) -> Option<isize> {
            let (number, ..) = self.screens.iter().find(|(_, area, _)| area.contains(p))?;
            Some(*number)
        }
        fn nearest(&self, p: Point) -> isize {
            self.closest(p).0
        }
        fn primary(&self) -> isize {
            self.at(Point::default()).unwrap()
        }
        fn cursor(&self) -> Point {
            self.cursor
        }
    }

    const MAIN: Rect = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };
    const PASS: Verdict = Verdict::Pass;
    const STAY: Verdict = Verdict::Drop { cursor_to: None };

    fn sent_to(x: i32, y: i32) -> Verdict {
        Verdict::Drop {
            cursor_to: Some(point(x, y)),
        }
    }

    /// A lock that has started on these screens.
    fn started(desk: &Desk) -> Lock {
        let mut lock = Lock::new(EDGE);
        lock.start(desk);
        lock
    }

    /// The main screen with the Edge beside it, and the cursor on the main screen.
    fn beside(edge: Rect) -> (Desk, Lock) {
        let desk = Desk::new(&[MAIN, edge], point(1000, 700));
        let lock = started(&desk);
        assert_eq!(lock.edge.unwrap().area, edge);
        (desk, lock)
    }

    // ---------- against the script ----------

    fn two(numbers: &str) -> Point {
        let (x, y) = numbers.split_once(',').unwrap();
        point(x.parse().unwrap(), y.parse().unwrap())
    }

    /// "<number>=<left>,<top>,<right>,<bottom>", or with "!" after the number when Windows can't tell the area.
    fn golden_screen(text: &str) -> (isize, Rect, bool) {
        let (number, sides) = text.split_once('=').unwrap();
        let s: Vec<i32> = sides.split(',').map(|n| n.parse().unwrap()).collect();
        assert_eq!(s.len(), 4);
        (
            number.trim_end_matches('!').parse().unwrap(),
            area(s[0], s[1], s[2], s[3]),
            !number.ends_with('!'),
        )
    }

    fn or_none(p: Option<Point>) -> String {
        p.map_or("-".into(), |p| format!("{},{}", p.x, p.y))
    }

    #[test]
    fn the_lock_does_what_the_script_does_on_every_golden_line() {
        let mut lines = GOLDEN
            .lines()
            .filter(|line| !line.starts_with('#'))
            .peekable();
        let mut desk = Desk::default();
        let mut lock = Lock::new(EDGE);
        let mut name = "";
        let (mut layouts, mut events, mut dropped, mut sent, mut said) = (0, 0, 0, 0, 0);
        while let Some(line) = lines.next() {
            let words: Vec<&str> = line.split(' ').collect();
            let mut says = None;
            match words[0] {
                "layout" => {
                    name = words[1];
                    layouts += 1;
                }
                "screens" => desk.screens = words[1..].iter().map(|s| golden_screen(s)).collect(),
                "cursor" => desk.cursor = two(words[1]),
                "run" => {
                    lock = Lock::new(Size {
                        width: words[1].parse().unwrap(),
                        height: words[2].parse().unwrap(),
                    });
                    says = Some(lock.start(&desk));
                }
                "check" => says = lock.find_edge(&desk),
                "event" => {
                    let message = usize::from_str_radix(words[2], 16).unwrap();
                    let extra = usize::from_str_radix(words[4], 16).unwrap();
                    let verdict = desk.event(
                        &mut lock,
                        (words[1].parse().unwrap(), message),
                        two(words[3]),
                        extra,
                    );
                    let (did, cursor_to) = match verdict {
                        Verdict::Pass => ("pass", None),
                        Verdict::Drop { cursor_to } => ("drop", cursor_to),
                    };
                    assert_eq!(
                        words[5..].join(" "),
                        format!(
                            "{did} {} {} {}",
                            or_none(cursor_to),
                            or_none(lock.last_outside),
                            or_none(Some(desk.cursor))
                        ),
                        "{name}: {line}"
                    );
                    events += 1;
                    dropped += usize::from(did == "drop");
                    sent += usize::from(cursor_to.is_some());
                }
                other => panic!("no such line: {other}"),
            }
            let expected = lines.next_if(|line| line.starts_with("out "));
            assert_eq!(
                says.map(|line| format!("out {line}")).as_deref(),
                expected,
                "{name}: {line}"
            );
            said += usize::from(expected.is_some());
        }
        // The file is all there, and not all of it is the same answer.
        assert!(layouts >= 25, "{layouts}");
        assert!(events >= 1500, "{events}");
        assert!(dropped >= 300 && dropped <= events - 300, "{dropped}");
        assert!(sent >= 150, "{sent}");
        assert!(said >= layouts + 10, "{said}");
    }

    // ---------- finding the Edge ----------

    #[test]
    fn the_edge_is_the_screen_of_exactly_that_size() {
        for other in [
            area(2560, 0, 5119, 720),
            area(2560, 0, 5121, 720),
            area(2560, 0, 5120, 719),
            area(2560, 0, 5120, 721),
            area(2560, 0, 3280, 2560),
        ] {
            let desk = Desk::new(&[MAIN, other], point(5, 5));
            let mut lock = Lock::new(EDGE);
            assert_eq!(lock.start(&desk), "Edge not found", "{other:?}");
            assert_eq!(lock.edge, None);
        }
        let desk = Desk::new(&[MAIN, area(-2560, -300, 0, 420)], point(5, 5));
        let mut lock = Lock::new(EDGE);
        assert_eq!(lock.start(&desk), "Edge at -2560,-300 to 0,420");
        assert_eq!(lock.edge.unwrap().screen, 2);
    }

    #[test]
    fn of_several_screens_of_that_size_the_last_one_listed_is_the_edge() {
        let (one, other) = (area(2560, 0, 5120, 720), area(0, 1440, 2560, 2160));
        let mut desk = Desk::new(&[one, MAIN, other], point(5, 5));
        assert_eq!(started(&desk).edge.unwrap().area, other);
        desk.screens.reverse();
        assert_eq!(started(&desk).edge.unwrap().area, one);
        // One whose area Windows can't tell does not count.
        desk.screens[2].2 = false;
        assert_eq!(started(&desk).edge.unwrap().area, other);
    }

    #[test]
    fn a_line_is_only_said_when_the_edge_came_went_or_moved() {
        let edge = area(2560, 0, 5120, 720);
        let mut desk = Desk::new(&[MAIN], point(5, 5));
        let mut lock = Lock::new(EDGE);
        assert_eq!(lock.start(&desk), "Edge not found");
        assert_eq!(lock.find_edge(&desk), None);
        desk.screens.push((2, edge, true));
        assert_eq!(
            lock.find_edge(&desk).as_deref(),
            Some("Edge at 2560,0 to 5120,720")
        );
        assert_eq!(lock.find_edge(&desk), None);
        // The same place under another number, as after it was unplugged for a moment: nothing to say, but it is
        // the new number that counts from here on.
        desk.screens[1].0 = 7;
        assert_eq!(lock.find_edge(&desk), None);
        assert_eq!(lock.edge.unwrap().screen, 7);
        assert_eq!(desk.moves(&mut lock, point(5120, 5)), sent_to(2559, 5));
        desk.screens[1].1 = area(2560, 100, 5120, 820);
        assert_eq!(
            lock.find_edge(&desk).as_deref(),
            Some("Edge at 2560,100 to 5120,820")
        );
        desk.screens.pop();
        assert_eq!(lock.find_edge(&desk).as_deref(), Some("Edge not found"));
        assert_eq!(lock.find_edge(&desk), None);
    }

    // ---------- touch ----------

    #[test]
    fn touch_and_pen_are_told_by_the_low_half_of_the_extra_info() {
        for touch in [
            0xFF51_5700usize,
            0xFF51_5780,
            0xFF51_57FF,
            0x1_FF51_5700,
            0xFFFF_FFFF_FF51_5701,
        ] {
            assert!(is_touch(touch), "{touch:x}");
        }
        for mouse in [
            0usize,
            0x51_5700,
            0xFF51_5600,
            0xFF51_5800,
            0xFE51_5700,
            0xFF51_5700 << 32,
            usize::MAX,
        ] {
            assert!(!is_touch(mouse), "{mouse:x}");
        }
    }

    #[test]
    fn a_tap_passes_wherever_it_is_and_is_not_where_the_mouse_was() {
        let (mut desk, mut lock) = beside(area(2560, 0, 5120, 720));
        for at in [
            point(3000, 300),
            point(2560, 0),
            point(100, 100),
            point(9999, 9999),
        ] {
            assert_eq!(desk.taps(&mut lock, at), PASS);
            assert_eq!(lock.last_outside, Some(point(1000, 700)));
        }
    }

    // ---------- mouse moves ----------

    #[test]
    fn a_move_off_the_edge_passes_and_is_remembered() {
        let (mut desk, mut lock) = beside(area(2560, 0, 5120, 720));
        assert_eq!(desk.moves(&mut lock, point(1200, 900)), PASS);
        assert_eq!(lock.last_outside, Some(point(1200, 900)));
    }

    #[test]
    fn the_edge_starts_at_its_left_and_top_and_ends_before_its_right_and_bottom() {
        let lock = started(&Desk::new(&[MAIN, area(-2560, 1000, 0, 1720)], point(5, 5)));
        for (x, y, on) in [
            (-2560, 1000, true),
            (-2561, 1000, false),
            (-2560, 999, false),
            (-1, 1719, true),
            (0, 1719, false),
            (-1, 1720, false),
            (-1300, 1300, true),
        ] {
            assert_eq!(lock.on_edge(point(x, y)), on, "{x},{y}");
        }
        assert!(!Lock::new(EDGE).on_edge(point(0, 0)));
    }

    #[test]
    fn a_move_onto_the_edge_is_dropped_on_whichever_side_it_is() {
        // For each side: the last point of the main screen before it, and the first of the Edge.
        for (edge, before, on) in [
            (area(2560, 0, 5120, 720), point(2559, 300), point(2560, 300)),
            (area(-2560, 200, 0, 920), point(0, 300), point(-1, 300)),
            (
                area(0, 1440, 2560, 2160),
                point(300, 1439),
                point(300, 1440),
            ),
            (area(0, -720, 2560, 0), point(300, 0), point(300, -1)),
        ] {
            let (mut desk, mut lock) = beside(edge);
            assert_eq!(desk.moves(&mut lock, before), PASS, "{edge:?}");
            assert_eq!(desk.moves(&mut lock, on), STAY, "{edge:?}");
            assert_eq!(desk.cursor, before);
            assert_eq!(lock.last_outside, Some(before));
        }
    }

    #[test]
    fn a_move_off_every_screen_stops_at_the_border_of_the_screen_the_cursor_is_on() {
        let (mut desk, mut lock) = beside(area(2560, 0, 5120, 720));
        for (to, kept) in [
            (point(-50, 300), (0, 300)),
            (point(300, -50), (300, 0)),
            (point(300, 1440), (300, 1439)),
            (point(-1, -1), (0, 0)),
            // Right of the main screen and below the Edge: Windows would put this one on the Edge.
            (point(2561, 721), (2559, 721)),
            (point(4000, 760), (2559, 760)),
        ] {
            assert_eq!(desk.moves(&mut lock, to), sent_to(kept.0, kept.1), "{to:?}");
            assert_eq!(lock.last_outside, Some(point(kept.0, kept.1)));
        }
    }

    #[test]
    fn a_move_off_every_screen_that_would_be_put_on_the_edge_is_dropped() {
        // The cursor is on the Edge after a tap, so there is no screen of its own to keep it on.
        let (mut desk, mut lock) = beside(area(2560, 0, 5120, 720));
        desk.taps(&mut lock, point(4000, 700));
        assert_eq!(desk.moves(&mut lock, point(4000, 730)), sent_to(1000, 700));
        // One that would be put on the main screen passes.
        desk.taps(&mut lock, point(4000, 700));
        assert_eq!(desk.moves(&mut lock, point(300, -20)), PASS);
        assert_eq!(lock.last_outside, Some(point(300, -20)));
        // And when Windows can't tell the area of the screen the cursor is on, the same two answers are left.
        let (mut desk, mut lock) = beside(area(2560, 0, 5120, 720));
        desk.screens[0].2 = false;
        assert_eq!(desk.moves(&mut lock, point(4000, 730)), STAY);
        assert_eq!(desk.moves(&mut lock, point(-20, 300)), PASS);
    }

    #[test]
    fn after_a_tap_the_cursor_goes_back_to_where_the_mouse_was() {
        let (mut desk, mut lock) = beside(area(-2560, 0, 0, 720));
        desk.moves(&mut lock, point(1500, 800));
        desk.taps(&mut lock, point(-1000, 300));
        assert_eq!(desk.cursor, point(-1000, 300));
        assert_eq!(desk.moves(&mut lock, point(-998, 301)), sent_to(1500, 800));
        assert_eq!(desk.moves(&mut lock, point(1502, 801)), PASS);
        // Straight off the Edge with one move: nothing to put back.
        desk.taps(&mut lock, point(-1, 300));
        assert_eq!(desk.moves(&mut lock, point(2, 300)), PASS);
        assert_eq!(lock.last_outside, Some(point(2, 300)));
    }

    #[test]
    fn a_cursor_that_was_never_seen_off_the_edge_goes_to_the_centre_of_the_main_screen() {
        let screens = [area(2560, 0, 5120, 720), MAIN];
        let mut desk = Desk::new(&screens, point(3000, 300));
        let mut lock = started(&desk);
        assert_eq!(lock.last_outside, None);
        assert_eq!(desk.moves(&mut lock, point(3001, 300)), sent_to(1280, 720));
        assert_eq!(lock.last_outside, Some(point(1280, 720)));
        // 0,0 when Windows can't tell where the main screen is.
        let mut desk = Desk::new(&screens, point(3000, 300));
        desk.screens[1].2 = false;
        let mut lock = started(&desk);
        assert_eq!(desk.moves(&mut lock, point(3001, 300)), sent_to(0, 0));
        // The only screen is the Edge.
        let mut desk = Desk::new(&[area(0, 0, 2560, 720)], point(5, 5));
        let mut lock = started(&desk);
        assert_eq!(desk.moves(&mut lock, point(6, 6)), sent_to(1280, 360));
        assert_eq!(desk.moves(&mut lock, point(-6, 6)), sent_to(1280, 360));
    }

    #[test]
    fn only_moves_are_looked_at_and_only_while_there_is_an_edge() {
        let (mut desk, mut lock) = beside(area(2560, 0, 5120, 720));
        let on = point(3000, 300);
        // Buttons, the wheel, and a code below 0 pass, and say nothing about where the mouse was.
        for (code, message) in [
            (0, 0x201),
            (0, 0x202),
            (0, 0x204),
            (0, 0x20A),
            (0, 0x20E),
            (-1, 0x200),
        ] {
            assert!(!lock.watches(code, message));
            assert_eq!(desk.event(&mut lock, (code, message), on, MOUSE), PASS);
            assert_eq!(lock.last_outside, Some(point(1000, 700)));
        }
        assert!(lock.watches(0, 0x200) && lock.watches(3, 0x200));
        let mut desk = Desk::new(&[MAIN], point(5, 5));
        let mut lock = started(&desk);
        assert!(!lock.watches(0, 0x200));
        assert_eq!(desk.moves(&mut lock, point(-10, 5000)), PASS);
        assert_eq!(lock.last_outside, Some(point(5, 5)));
    }

    // ---------- the rest ----------

    #[test]
    fn the_wait_for_stdin_ends_when_it_closes_or_fails_and_not_before() {
        struct Stdin(Vec<io::Result<usize>>);
        impl Read for Stdin {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                self.0.remove(0)
            }
        }
        let mut closes = Stdin(vec![
            Ok(3),
            Err(io::ErrorKind::Interrupted.into()),
            Ok(256),
            Ok(0),
            Ok(1),
        ]);
        wait_for_close(&mut closes);
        assert_eq!(closes.0.len(), 1);
        let mut fails = Stdin(vec![Ok(3), Err(io::ErrorKind::BrokenPipe.into()), Ok(1)]);
        wait_for_close(&mut fails);
        assert_eq!(fails.0.len(), 1);
    }
}
