// edge-native audio [--bands <N>] [--process-match <names>]
// Audio bridge for the Apple Music Edge helper, like apple-music-edge/helper/audio.ps1.
// - Captures what Windows is playing (WASAPI loopback) and turns it into visualizer bars. The bars only move while
//   a player is itself making sound (its own level meter gates them).
// - Reads and sets the players' volume in the Windows volume mixer.
// Writes to stdout: "V <bars>" (one character per bar, '0'..'o' = 0..63) and "S <volume 0-1> <muted 0|1> <found 0|1>".
// Reads from stdin, one per line: "vis on", "vis off", "vol <0-1>", "mute <0|1>".
//
// The thread that calls run() owns all state and makes every call to Windows; the stdin reader only puts lines in
// its channel. Windows is not asked to call back: the default output, the players and their volume are looked at
// again every so often.
// Unlike the script, "vis off" lets go of the capture, so the bridge then sleeps; and without a sound device it
// says so once and keeps looking, with "S 1 0 0" on stdout.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, PWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IAudioCaptureClient, IAudioClient, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::failure::Failure;
use crate::spectrum::{Analyzer, Format, Samples};
use crate::try_write_line;

const DEFAULT_BANDS: usize = 48;
const MAX_BANDS: usize = 256;
const DEFAULT_PROCESS_MATCH: &str = "AppleMusic|AMPLibraryAgent|iTunes|apple-music-rust";

/// A line of bars this often while the visualizer is on.
const FRAME: Duration = Duration::from_millis(33);
/// The capture buffer: 200 ms, in Windows' 100 ns units.
const CAPTURE_BUFFER: i64 = 2_000_000;
/// A player whose own level meter peaks below this is silent, and the bars rest.
const SILENT_BELOW: f32 = 0.0005;
/// How often the default output is checked for having changed.
const OUTPUT_CHECK: Duration = Duration::from_secs(3);
/// After a failure, and without a sound device, the next try is this much later.
const RETRY: Duration = Duration::from_secs(2);
/// How often the players are looked for: while none is found, and once one is.
const SCAN_WITHOUT_PLAYER: Duration = Duration::from_secs(2);
const SCAN_WITH_PLAYER: Duration = Duration::from_secs(10);
/// How often the volume is read. It is also read right after a command that sets it.
const STATUS_EVERY: Duration = Duration::from_millis(100);
/// Without a capture there is nothing to do in between: the loop only wakes this often, or for a command.
const IDLE_WAIT: Duration = Duration::from_millis(250);
/// A failure that stays is written to stderr once. After this long without any failure, one counts as new again.
const QUIET_AGAIN_AFTER: Duration = Duration::from_secs(30);
/// How long the process may go on after stdin closed, whatever the main thread is waiting for.
const EXIT_GRACE: Duration = Duration::from_millis(250);

/// What `audio` was asked to do.
#[derive(Debug, PartialEq, Clone)]
pub struct Options {
    /// How many bars a line has.
    pub bands: usize,
    /// The names of the players' processes.
    pub names: Vec<String>,
}

/// Parses the arguments after `audio`. Pure: no call to Windows.
pub fn parse_args<I: Iterator<Item = String>>(mut args: I) -> Result<Options, String> {
    let (mut bands, mut names) = (None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bands" if bands.is_some() => return Err("--bands was given twice".into()),
            "--bands" => match args.next() {
                Some(value) => bands = Some(parse_bands(&value)?),
                None => return Err("--bands needs the number of bars".into()),
            },
            "--process-match" if names.is_some() => {
                return Err("--process-match was given twice".into())
            }
            "--process-match" => match args.next() {
                Some(value) => names = Some(parse_names(&value)?),
                None => return Err("--process-match needs the names to look for".into()),
            },
            other => return Err(format!("unexpected argument \"{other}\" after audio")),
        }
    }
    Ok(Options {
        bands: bands.unwrap_or(DEFAULT_BANDS),
        names: names.map_or_else(|| parse_names(DEFAULT_PROCESS_MATCH), Ok)?,
    })
}

fn parse_bands(value: &str) -> Result<usize, String> {
    // Digits only: usize::from_str would also take a leading "+".
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("--bands \"{value}\" is not a whole number"));
    }
    match value.parse::<usize>() {
        Ok(bands @ 1..=MAX_BANDS) => Ok(bands),
        _ => Err(format!("--bands {value} is out of range (1-{MAX_BANDS})")),
    }
}

/// Plain names separated by "|". Unlike audio.ps1's -ProcessMatch this is not a regular expression.
fn parse_names(value: &str) -> Result<Vec<String>, String> {
    let names: Vec<String> = value.split('|').map(str::to_string).collect();
    if names.iter().any(String::is_empty) {
        // An empty name would be part of every process's name.
        return Err(format!("--process-match \"{value}\" has an empty name"));
    }
    Ok(names)
}

/// Whether a process's name contains one of the names, whatever the case.
fn process_matches(names: &[String], process: &str) -> bool {
    let process = process.to_lowercase();
    names
        .iter()
        .any(|name| process.contains(&name.to_lowercase()))
}

/// A process's name the way the script sees it (.NET's Process.ProcessName): the file name of its exe, without
/// the folders and without ".exe".
fn image_name(path: &str) -> &str {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    match file.len().checked_sub(4) {
        Some(at) if file.is_char_boundary(at) && file[at..].eq_ignore_ascii_case(".exe") => {
            &file[..at]
        }
        _ => file,
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Command {
    Vis(bool),
    Volume(f32),
    Mute(bool),
}

/// A line from stdin. None when it is not a command (such a line is ignored), Err for a volume that is not a number.
/// Read the way the script reads it: the words in lower case, with one space.
fn parse_command(line: &str) -> Option<Result<Command, String>> {
    let line = line.trim();
    if line == "vis on" {
        Some(Ok(Command::Vis(true)))
    } else if line == "vis off" {
        Some(Ok(Command::Vis(false)))
    } else if let Some(level) = line.strip_prefix("vol ") {
        let level = level.trim();
        Some(match level.parse::<f32>() {
            Ok(volume) if volume.is_finite() => Ok(Command::Volume(volume.clamp(0.0, 1.0))),
            // The line that failed is written out with it.
            _ => Err("not a number".into()),
        })
    } else if line.starts_with("mute ") {
        // As the script reads it: on when the line ends in 1, off for anything else.
        Some(Ok(Command::Mute(line.ends_with('1'))))
    } else {
        None
    }
}

/// The volume the way the script writes it: .NET's "0.###" for a float, which rounds twice. First to 7 digits that
/// count, then to 3 decimals, and both times a 5 goes up. So 0.1235, which as a float is 0.12349999..., is 0.124.
fn volume_text(volume: f32) -> String {
    if volume.is_nan() {
        return "NaN".into();
    }
    if volume.is_infinite() {
        return if volume > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        }
        .into();
    }
    // Every digit of the float: none has more than 149 decimals.
    let exact = format!("{:.149}", f64::from(volume.abs()));
    let (whole, decimals) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut digits: Vec<u8> = whole
        .bytes()
        .chain(decimals.bytes())
        .map(|b| b - b'0')
        .collect();
    let mut point = whole.len();
    if let Some(first) = digits.iter().position(|&digit| digit != 0) {
        round_digits(&mut digits, &mut point, first + 7);
    }
    let decimals = point + 3;
    round_digits(&mut digits, &mut point, decimals);

    let text = |digits: &[u8]| {
        digits
            .iter()
            .map(|digit| char::from(b'0' + digit))
            .collect::<String>()
    };
    let whole = text(&digits[..point]);
    let whole = whole.trim_start_matches('0');
    let decimals = text(&digits[point..point + 3]);
    let decimals = decimals.trim_end_matches('0');
    let mut out = String::new();
    // Minus nothing is nothing.
    if volume < 0.0 && !(whole.is_empty() && decimals.is_empty()) {
        out.push('-');
    }
    out.push_str(if whole.is_empty() { "0" } else { whole });
    if !decimals.is_empty() {
        out.push('.');
        out.push_str(decimals);
    }
    out
}

/// Rounds a number, given as its digits with `point` of them before the decimal point, to its first `keep` digits.
/// The digits after those become 0, and a 5 goes up.
fn round_digits(digits: &mut Vec<u8>, point: &mut usize, keep: usize) {
    if keep >= digits.len() {
        return;
    }
    let up = digits[keep] >= 5;
    digits[keep..].fill(0);
    if !up {
        return;
    }
    for digit in digits[..keep].iter_mut().rev() {
        if *digit < 9 {
            *digit += 1;
            return;
        }
        *digit = 0;
    }
    digits.insert(0, 1);
    *point += 1;
}

/// The S line: a player's volume and whether it is muted, or None when no player is found.
fn status_line(player: Option<(f32, bool)>) -> String {
    match player {
        Some((volume, muted)) => format!("S {} {} 1", volume_text(volume), u8::from(muted)),
        None => "S 1 0 0".into(),
    }
}

/// When the next line of bars is due after one that was due at `due` and written at `now`: 33 ms after it was
/// due, so that the pace holds; or 33 ms from now when that has passed already, so that no line is made up for.
fn next_frame(due: Instant, now: Instant) -> Instant {
    if due + FRAME > now {
        due + FRAME
    } else {
        now + FRAME
    }
}

/// stderr, which the Node helper copies into its log line by line. A failure that stays (no sound device, a device
/// that another program holds) comes round every two seconds, so each is written once.
struct Log<W: Write> {
    to: W,
    /// The failures that were written, by what tells one from another.
    told: Vec<String>,
    /// When something last failed, written or not.
    failed_at: Option<Instant>,
    /// The last line written.
    last: String,
}

impl<W: Write> Log<W> {
    fn new(to: W) -> Self {
        Self {
            to,
            told: Vec::new(),
            failed_at: None,
            last: String::new(),
        }
    }

    /// Something that is not a failure. Not written twice in a row.
    fn note(&mut self, line: &str) {
        if self.last != line {
            self.write(line);
        }
    }

    /// A failure. `kind` tells it from another one; the line itself may say more (the command that failed).
    fn failure(&mut self, now: Instant, kind: &str, line: &str) {
        self.settle(now);
        self.failed_at = Some(now);
        if !self.told.iter().any(|told| told == kind) {
            // No list of failures gets long, but nothing here may grow without end.
            if self.told.len() >= 64 {
                self.told.clear();
            }
            self.told.push(kind.to_string());
            self.write(line);
        }
    }

    /// Forgets the failures that were written once nothing has failed for a while.
    fn settle(&mut self, now: Instant) {
        if self
            .failed_at
            .is_some_and(|at| now.saturating_duration_since(at) >= QUIET_AGAIN_AFTER)
        {
            self.failed_at = None;
            self.told.clear();
        }
    }

    fn write(&mut self, line: &str) {
        let _ = try_write_line(&mut self.to, line);
        self.last = line.to_string();
    }
}

/// The default output device.
struct Output {
    device: IMMDevice,
    id: String,
}

/// The players' entries in the volume mixer.
#[derive(Default)]
struct Players {
    /// The most active one: its volume is the one reported.
    volume: Option<ISimpleAudioVolume>,
    /// All of them: a volume or mute command goes to each.
    volumes: Vec<ISimpleAudioVolume>,
    meters: Vec<IAudioMeterInformation>,
}

/// A running loopback capture of the default output.
struct Capture {
    client: IAudioClient,
    packets: IAudioCaptureClient,
    samples: Samples,
}

impl Capture {
    /// Shared mode, loopback, 200 ms buffer, in the format Windows mixes in.
    fn open(output: &Output) -> Result<Self, Failure> {
        // SAFETY: plain COM calls on a live device. The mix format is Windows' to hand out and ours to free: it is
        // read while it is alive, and freed once, whether or not the calls in between worked.
        unsafe {
            let client: IAudioClient = output.device.Activate(CLSCTX_ALL, None)?;
            let mix = client.GetMixFormat()?;
            let start = &*mix.cast::<[u8; 18]>();
            let header = std::slice::from_raw_parts(mix.cast::<u8>(), Format::header_len(start));
            let format = Format::parse(header);
            let started = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                CAPTURE_BUFFER,
                0,
                mix,
                None,
            );
            CoTaskMemFree(Some(mix.cast_const().cast()));
            started?;
            let format = format.ok_or_else(|| Failure("the mix format is cut short".into()))?;
            let packets: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok(Self {
                client,
                packets,
                samples: Samples::new(format),
            })
        }
    }

    /// Takes in everything the device has captured since the last time.
    fn drain(&mut self) -> Result<(), Failure> {
        let block = usize::from(self.samples.format().block_align);
        // SAFETY: GetBuffer hands out `frames` frames of `block` bytes each, which stay valid until ReleaseBuffer.
        // They are only read in between.
        unsafe {
            let mut waiting = self.packets.GetNextPacketSize()?;
            while waiting > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                self.packets
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
                let bytes = if data.is_null() {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(data, frames as usize * block)
                };
                self.samples.push(bytes, frames as usize, silent);
                let _ = self.packets.ReleaseBuffer(frames);
                waiting = self.packets.GetNextPacketSize()?;
            }
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: a plain COM call on a live client.
        let _ = unsafe { self.client.Stop() };
    }
}

/// Takes a string that Windows allocated for the caller, and frees it.
///
/// # Safety
/// `text` must be null or a NUL-terminated string from CoTaskMemAlloc that nothing else frees.
unsafe fn take_string(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller says it is a string, and ours to free.
    unsafe {
        let string = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.as_ptr().cast_const().cast()));
        string
    }
}

fn default_output(enumerator: &IMMDeviceEnumerator) -> Result<Output, Failure> {
    // SAFETY: plain COM calls; GetId's string is ours to free.
    unsafe {
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let id = take_string(device.GetId()?);
        Ok(Output { device, id })
    }
}

/// The name of a running process, or None when it is gone.
fn process_name(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed again, and the buffer is as long as the call is told.
    let path = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .ok()
            .and_then(|process| {
                let mut path = [0u16; 1024];
                let mut len = path.len() as u32;
                let named = QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    PWSTR(path.as_mut_ptr()),
                    &mut len,
                );
                let _ = CloseHandle(process);
                named.ok()?;
                Some(String::from_utf16_lossy(
                    &path[..(len as usize).min(path.len())],
                ))
            })
    };
    // A process that may not be opened (it runs as somebody else) is still in the list of all processes, which is
    // where the script gets every name from.
    let path = path.or_else(|| listed_process_name(pid))?;
    Some(image_name(&path).to_string())
}

fn listed_process_name(pid: u32) -> Option<String> {
    // SAFETY: the snapshot is closed again, and the entry says how large it is.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut name = None;
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if entry.th32ProcessID == pid {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(entry.szExeFile.len());
                name = Some(String::from_utf16_lossy(&entry.szExeFile[..len]));
                break;
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        name
    }
}

/// Finds the players among the programs that play sound on the output.
fn find_players(output: &Output, names: &[String]) -> Result<Players, Failure> {
    // SAFETY: plain COM calls on live objects.
    unsafe {
        // Asked for anew every time, as the script does: a manager that is kept does not list later sessions.
        let manager: IAudioSessionManager2 = output.device.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        let mut players = Players::default();
        let mut most_active = -1;
        for index in 0..sessions.GetCount()? {
            // One session that is just going away does not spoil the look at the others. (In the script it does.)
            let found = (|| -> windows::core::Result<_> {
                let session: IAudioSessionControl2 = sessions.GetSession(index)?.cast()?;
                // 0 is the session of Windows' own sounds.
                let pid = session.GetProcessId()?;
                if pid == 0 || !process_name(pid).is_some_and(|name| process_matches(names, &name))
                {
                    return Ok(None);
                }
                let state = session.GetState()?.0;
                let volume: ISimpleAudioVolume = session.cast()?;
                let meter: IAudioMeterInformation = session.cast()?;
                Ok(Some((state, volume, meter)))
            })();
            let Ok(Some((state, volume, meter))) = found else {
                continue;
            };
            // The script's rule: the first session with the highest state (0 inactive, 1 active, 2 expired).
            if state > most_active {
                most_active = state;
                players.volume = Some(volume.clone());
            }
            players.volumes.push(volume);
            players.meters.push(meter);
        }
        Ok(players)
    }
}

enum Message {
    /// A line from stdin.
    Line(String),
    /// stdin is closed: the Node helper is gone or wants the bridge to stop.
    StdinClosed,
}

/// Hands every line from stdin to the main thread. When stdin closes the process ends, also when the main thread
/// is stuck in a call to Windows.
fn read_commands(to_main: Sender<Message>) {
    let mut stdin = io::stdin().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        match stdin.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&line).into_owned();
                if to_main.send(Message::Line(text)).is_err() {
                    return;
                }
            }
        }
    }
    let _ = to_main.send(Message::StdinClosed);
    thread::sleep(EXIT_GRACE);
    std::process::exit(0);
}

struct Bridge {
    options: Options,
    log: Log<io::Stderr>,
    /// Passed along with every volume change, so that whoever listens can tell it is ours.
    context: GUID,
    enumerator: Option<IMMDeviceEnumerator>,
    output: Option<Output>,
    /// Only while the visualizer is on.
    capture: Option<Capture>,
    players: Players,
    analyzer: Analyzer,
    vis_on: bool,
    /// Whether the last line of bars was the empty one.
    was_silent: bool,
    last_status: String,
    /// When the default output is looked for again, while there is none.
    retry_at: Instant,
    output_checked_at: Instant,
    scanned_at: Option<Instant>,
    status_at: Option<Instant>,
    frame_at: Instant,
}

impl Bridge {
    fn new(options: Options, now: Instant) -> Self {
        Self {
            options,
            log: Log::new(io::stderr()),
            context: GUID::new().unwrap_or_default(),
            enumerator: None,
            output: None,
            capture: None,
            players: Players::default(),
            analyzer: Analyzer::new(),
            vis_on: true,
            was_silent: false,
            last_status: String::new(),
            retry_at: now,
            output_checked_at: now,
            scanned_at: None,
            status_at: None,
            frame_at: now,
        }
    }

    /// Everything that is due at `now`. Err only when stdout is gone.
    fn step(&mut self, now: Instant) -> io::Result<()> {
        self.log.settle(now);
        self.check_output(now)?;
        self.find_output(now);
        // Before the capture: one that can't be opened lets go of the output, and the volume has to go on.
        if let Some(output) = &self.output {
            let every = if self.players.volume.is_some() {
                SCAN_WITH_PLAYER
            } else {
                SCAN_WITHOUT_PLAYER
            };
            if self
                .scanned_at
                .is_none_or(|at| now.saturating_duration_since(at) > every)
            {
                self.scanned_at = Some(now);
                match find_players(output, &self.options.names) {
                    Ok(players) => self.players = players,
                    Err(Failure(why)) => self.failed(now, format!("session scan failed: {why}")),
                }
            }
        }
        self.capture(now)?;
        if self
            .status_at
            .is_none_or(|at| now.saturating_duration_since(at) >= STATUS_EVERY)
        {
            self.report(now)?;
        }
        if self.capture.is_some() && now >= self.frame_at {
            self.frame_at = next_frame(self.frame_at, now);
            self.frame()?;
        }
        Ok(())
    }

    /// Every three seconds: is the output that is in use still the default one?
    fn check_output(&mut self, now: Instant) -> io::Result<()> {
        let (Some(output), Some(enumerator)) = (&self.output, &self.enumerator) else {
            return Ok(());
        };
        if now.saturating_duration_since(self.output_checked_at) <= OUTPUT_CHECK {
            return Ok(());
        }
        self.output_checked_at = now;
        match default_output(enumerator) {
            Ok(default) if default.id == output.id => Ok(()),
            Ok(_) => {
                self.log.note("default output changed, reopening capture");
                self.players = Players::default();
                self.retry_at = now;
                self.close_capture()
            }
            Err(Failure(why)) => {
                // No default output any more, so no players either.
                self.failed(now, format!("capture error: {why}"));
                self.players = Players::default();
                self.retry_at = now + RETRY;
                self.close_capture()
            }
        }
    }

    /// Looks for the default output while there is none in use. Without one there are no players either.
    fn find_output(&mut self, now: Instant) {
        if self.output.is_some() || now < self.retry_at {
            return;
        }
        let found = (|| {
            if self.enumerator.is_none() {
                // SAFETY: a plain COM call; COM is set up in run().
                let enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) };
                self.enumerator = Some(enumerator?);
            }
            match &self.enumerator {
                Some(enumerator) => default_output(enumerator),
                None => Err(Failure("no device enumerator".into())),
            }
        })();
        match found {
            Ok(output) => {
                self.output = Some(output);
                self.output_checked_at = now;
                // The players are looked for on the new output right away.
                self.scanned_at = None;
            }
            Err(Failure(why)) => {
                self.players = Players::default();
                self.failed(now, format!("capture error: {why}"));
                self.retry_at = now + RETRY;
            }
        }
    }

    /// Opens the capture when the visualizer wants one, and takes in what it has captured.
    fn capture(&mut self, now: Instant) -> io::Result<()> {
        if !self.vis_on {
            return Ok(());
        }
        let Some(output) = &self.output else {
            return Ok(());
        };
        let drained = match &mut self.capture {
            Some(capture) => capture.drain(),
            None => Capture::open(output).map(|capture| {
                self.log.note(&capture.samples.format().describe());
                self.capture = Some(capture);
                self.frame_at = now + FRAME;
            }),
        };
        if let Err(Failure(why)) = drained {
            // The whole of it is opened again in two seconds, the default output included. The players stay.
            self.failed(now, format!("capture error: {why}"));
            self.retry_at = now + RETRY;
            self.close_capture()?;
        }
        Ok(())
    }

    /// Lets go of the capture and the output it was on. Bars that were up come down: nothing follows them for now.
    fn close_capture(&mut self) -> io::Result<()> {
        self.output = None;
        if self.capture.take().is_some() && !self.was_silent {
            self.was_silent = true;
            return self.bars(&"0".repeat(self.options.bands));
        }
        Ok(())
    }

    fn failed(&mut self, now: Instant, line: String) {
        self.log.failure(now, &line, &line);
    }

    fn bars(&self, bars: &str) -> io::Result<()> {
        try_write_line(io::stdout(), &format!("V {bars}"))
    }

    /// One line of bars: the spectrum while a player makes sound, and one empty line when it stops.
    fn frame(&mut self) -> io::Result<()> {
        let Some(capture) = &self.capture else {
            return Ok(());
        };
        let (mut peak, mut gone) = (0f32, false);
        for meter in &self.players.meters {
            // SAFETY: a plain COM call on a live object.
            match unsafe { meter.GetPeakValue() } {
                Ok(level) if level > peak => peak = level,
                Ok(_) => {}
                Err(_) => {
                    gone = true;
                    break;
                }
            }
        }
        if gone {
            // A player is gone: they are looked for again within two seconds.
            self.players.meters.clear();
            self.players.volume = None;
        }
        let silent = peak < SILENT_BELOW;
        let written = if !silent {
            let bars = self.analyzer.bars(&capture.samples, self.options.bands);
            self.bars(&bars)
        } else if !self.was_silent {
            self.bars(&"0".repeat(self.options.bands))
        } else {
            Ok(())
        };
        self.was_silent = silent;
        written
    }

    /// Reads the volume and writes the S line when it is not the last one written.
    fn report(&mut self, now: Instant) -> io::Result<()> {
        self.status_at = Some(now);
        let player = self.players.volume.as_ref().and_then(|volume| {
            // SAFETY: plain COM calls on a live object.
            unsafe {
                let level = volume.GetMasterVolume().ok()?;
                Some((level, volume.GetMute().ok()?.as_bool()))
            }
        });
        if player.is_none() {
            // A player that can't be read any more is gone: it is looked for again within two seconds.
            self.players.volume = None;
        }
        let line = status_line(player);
        if line != self.last_status {
            try_write_line(io::stdout(), &line)?;
            self.last_status = line;
        }
        Ok(())
    }

    /// Does what a line from stdin asks. Err only when stdout is gone.
    fn command(&mut self, line: &str, now: Instant) -> io::Result<()> {
        let line = line.trim();
        let Some(command) = parse_command(line) else {
            return Ok(());
        };
        let done = command.map_err(Failure).and_then(|command| {
            match command {
                Command::Vis(true) => self.vis_on = true,
                Command::Vis(false) => {
                    // The capture is let go of, the output and the players are not: the volume goes on.
                    self.vis_on = false;
                    self.capture = None;
                }
                Command::Volume(level) => {
                    for volume in &self.players.volumes {
                        // SAFETY: plain COM calls on a live object; the context outlives them.
                        unsafe {
                            volume.SetMasterVolume(level, &self.context)?;
                            if level > 0.0 {
                                volume.SetMute(false, &self.context)?;
                            }
                        }
                    }
                }
                Command::Mute(muted) => {
                    for volume in &self.players.volumes {
                        // SAFETY: as above.
                        unsafe { volume.SetMute(muted, &self.context)? };
                    }
                }
            }
            Ok(command)
        });
        match done {
            // What the command did is reported at once, not at the next look.
            Ok(Command::Volume(_) | Command::Mute(_)) => self.report(now),
            Ok(Command::Vis(_)) => Ok(()),
            Err(Failure(why)) => {
                let verb = line.split(' ').next().unwrap_or(line);
                // Dragging the volume sends many of these: one line for all that fail the same way.
                self.log.failure(
                    now,
                    &format!("command {verb} failed: {why}"),
                    &format!("command '{line}' failed: {why}"),
                );
                Ok(())
            }
        }
    }

    /// Waits for the next line of bars, or without a capture for a command or a quarter of a second, and does the
    /// commands that came in. False when it is time to stop: stdin closed, or stdout is gone.
    fn wait(&mut self, messages: &Receiver<Message>) -> bool {
        let mut next = if self.capture.is_some() {
            // Not a wait on the channel: Windows only wakes that one up on its clock's coarse ticks, which would
            // make the bars stutter. A command waits for the next line of bars, 33 ms at most.
            thread::sleep(self.frame_at.saturating_duration_since(Instant::now()));
            messages.try_recv().ok()
        } else {
            match messages.recv_timeout(IDLE_WAIT) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        };
        while let Some(message) = next {
            match message {
                Message::Line(line) => {
                    if self.command(&line, Instant::now()).is_err() {
                        return false;
                    }
                }
                Message::StdinClosed => return false,
            }
            next = match messages.try_recv() {
                Ok(message) => Some(message),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return false,
            };
        }
        true
    }
}

/// Runs the bridge until stdin closes or stdout is gone.
pub fn run(options: Options) -> ExitCode {
    let could_not_start = |why: &str| {
        crate::write_line(
            io::stderr(),
            &format!("edge-native: audio could not start: {why}"),
        );
        ExitCode::from(1)
    };
    if let Err(error) = windows::core::init_mta() {
        let Failure(why) = error.into();
        return could_not_start(&why);
    }
    let (to_main, messages) = mpsc::channel();
    let reader = thread::Builder::new().name("stdin".into());
    if let Err(error) = reader.spawn(move || read_commands(to_main)) {
        return could_not_start(&error.to_string());
    }

    let mut bridge = Bridge::new(options, Instant::now());
    loop {
        if bridge.step(Instant::now()).is_err() || !bridge.wait(&messages) {
            return ExitCode::SUCCESS;
        }
    }
}

// Nothing here may open a sound device or touch a program's volume: these tests cover the pure parts only.
#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = include_str!("../testdata/audio-golden.txt");

    fn parse(args: &[&str]) -> Result<Options, String> {
        parse_args(args.iter().map(|a| a.to_string()))
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn the_defaults_are_the_scripts() {
        assert_eq!(
            parse(&[]),
            Ok(Options {
                bands: 48,
                names: names(&[
                    "AppleMusic",
                    "AMPLibraryAgent",
                    "iTunes",
                    "apple-music-rust"
                ])
            })
        );
    }

    #[test]
    fn bands_and_names_are_taken_in_either_order() {
        let want = Options {
            bands: 24,
            names: names(&["AppleMusic", "My Player", "foo_bar-2"]),
        };
        let list = "AppleMusic|My Player|foo_bar-2";
        assert_eq!(
            parse(&["--bands", "24", "--process-match", list]),
            Ok(want.clone())
        );
        assert_eq!(parse(&["--process-match", list, "--bands", "24"]), Ok(want));
        assert_eq!(parse(&["--bands", "1"]).map(|o| o.bands), Ok(1));
        assert_eq!(parse(&["--bands", "256"]).map(|o| o.bands), Ok(256));
        assert_eq!(parse(&["--bands", "048"]).map(|o| o.bands), Ok(48));
        assert_eq!(
            parse(&["--process-match", "no-such-player-xyz"]).map(|o| o.names),
            Ok(names(&["no-such-player-xyz"]))
        );
    }

    #[test]
    fn bands_must_be_a_whole_number_from_1_to_256() {
        for bad in [
            "0",
            "257",
            "1000",
            "99999999999999999999",
            "-1",
            "+48",
            "48.0",
            "4 8",
            " 48",
            "0x30",
            "abc",
            "",
        ] {
            assert!(parse(&["--bands", bad]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            &["--bands"][..],
            &["--process-match"],
            &["--bands", "48", "--bands", "48"],
            &["--process-match", "a", "--process-match", "b"],
            &["48"],
            &["--bands", "48", "more"],
            &["--Bands", "48"],
            &["-Bands", "48"],
            &["--app-match", "edge"],
            &["--bogus"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_empty_name_is_refused() {
        // An empty name would be part of every process's name.
        for bad in ["", "|", "AppleMusic|", "|AppleMusic", "a||b"] {
            assert!(parse(&["--process-match", bad]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_process_matches_when_its_name_contains_a_name_whatever_the_case() {
        let apple = names(&[
            "AppleMusic",
            "AMPLibraryAgent",
            "iTunes",
            "apple-music-rust",
        ]);
        for process in [
            "AppleMusic",
            "applemusic",
            "AMPLibraryAgent",
            "iTunes",
            "ITUNES",
            "apple-music-rust",
            "my-apple-music-rust-2",
        ] {
            assert!(process_matches(&apple, process), "{process}");
        }
        for process in ["msedge", "Spotify", "Music", "apple-music", "", "audiodg"] {
            assert!(!process_matches(&apple, process), "{process}");
        }
        assert!(!process_matches(&[], "AppleMusic"));
        // A name is plain text, not a pattern.
        assert!(!process_matches(&names(&[".*"]), "AppleMusic"));
        assert!(!process_matches(&names(&["Apple.usic"]), "AppleMusic"));
        assert!(!process_matches(
            &names(&["no-such-player-xyz"]),
            "AppleMusic"
        ));
    }

    #[test]
    fn a_process_is_named_after_its_exe() {
        assert_eq!(
            image_name(r"C:\Program Files\WindowsApps\AppleInc.AppleMusicWin_1.0\AppleMusic.exe"),
            "AppleMusic"
        );
        assert_eq!(
            image_name(r"C:\Tools\apple-music-rust.EXE"),
            "apple-music-rust"
        );
        assert_eq!(image_name("iTunes.exe"), "iTunes");
        assert_eq!(image_name("C:/Tools/player.exe"), "player");
        // Only ".exe" is taken off, as .NET does.
        assert_eq!(image_name(r"C:\Tools\player.v2.exe"), "player.v2");
        assert_eq!(image_name(r"C:\Tools\player.com"), "player.com");
        assert_eq!(image_name("System"), "System");
        assert_eq!(image_name(".exe"), "");
        assert_eq!(image_name("exe"), "exe");
        assert_eq!(image_name("é.exe"), "é");
        assert_eq!(image_name("ééé"), "ééé");
        assert_eq!(image_name(""), "");
    }

    #[test]
    fn commands() {
        assert_eq!(parse_command("vis on"), Some(Ok(Command::Vis(true))));
        assert_eq!(parse_command("vis off"), Some(Ok(Command::Vis(false))));
        assert_eq!(parse_command("vol 0.35"), Some(Ok(Command::Volume(0.35))));
        assert_eq!(parse_command("vol 0"), Some(Ok(Command::Volume(0.0))));
        assert_eq!(parse_command("vol 1"), Some(Ok(Command::Volume(1.0))));
        assert_eq!(parse_command("vol 1e-7"), Some(Ok(Command::Volume(1e-7))));
        assert_eq!(parse_command("mute 1"), Some(Ok(Command::Mute(true))));
        assert_eq!(parse_command("mute 0"), Some(Ok(Command::Mute(false))));
        // With the line ending Node sends, and with spaces around.
        assert_eq!(parse_command("vis off\r\n"), Some(Ok(Command::Vis(false))));
        assert_eq!(
            parse_command("  vol  0.5 \n"),
            Some(Ok(Command::Volume(0.5)))
        );
        assert_eq!(parse_command("mute 1\n"), Some(Ok(Command::Mute(true))));
    }

    #[test]
    fn a_volume_is_kept_between_0_and_1() {
        assert_eq!(parse_command("vol 1.5"), Some(Ok(Command::Volume(1.0))));
        assert_eq!(parse_command("vol -0.2"), Some(Ok(Command::Volume(0.0))));
        assert_eq!(parse_command("vol 1e30"), Some(Ok(Command::Volume(1.0))));
        for bad in ["abc", "0,5", "nan", "inf", "-inf", "1e39", "1 2", "0x1"] {
            let parsed = parse_command(&format!("vol {bad}"));
            assert!(matches!(parsed, Some(Err(_))), "{bad:?}: {parsed:?}");
        }
    }

    #[test]
    fn mute_is_on_only_when_the_line_ends_in_1() {
        // The script's rule.
        assert_eq!(parse_command("mute 11"), Some(Ok(Command::Mute(true))));
        assert_eq!(parse_command("mute true"), Some(Ok(Command::Mute(false))));
        assert_eq!(parse_command("mute 10"), Some(Ok(Command::Mute(false))));
    }

    #[test]
    fn other_lines_are_ignored() {
        for line in [
            "",
            "\n",
            "vis",
            "vis  on",
            "Vis on",
            "VIS OFF",
            "vol",
            "vol0.5",
            "mute",
            "mute1",
            "play",
            "volume 3",
            "{\"vis\":true}",
        ] {
            assert_eq!(parse_command(line), None, "{line:?}");
        }
    }

    // The S line is the script's own (ReportVolume, run by the harness) for 354 volumes: the ones a mixer has, the
    // ones that sit on a rounding step, and ones no mixer has (above 1, below 0, not a number).
    #[test]
    fn the_status_line_is_the_scripts_for_every_golden_volume() {
        let mut volumes = 0;
        for line in GOLDEN.lines().filter(|line| line.starts_with("status ")) {
            let words: Vec<&str> = line.splitn(4, ' ').collect();
            let player = match words[1] {
                "none" | "failed" => None,
                bits => Some((
                    f32::from_bits(u32::from_str_radix(bits, 16).unwrap()),
                    words[2] == "1",
                )),
            };
            assert_eq!(status_line(player), words[3], "{line}");
            volumes += 1;
        }
        assert_eq!(volumes, 356);
    }

    #[test]
    fn the_volume_has_up_to_three_decimals() {
        assert_eq!(status_line(None), "S 1 0 0");
        assert_eq!(status_line(Some((1.0, false))), "S 1 0 1");
        assert_eq!(status_line(Some((0.0, true))), "S 0 1 1");
        assert_eq!(status_line(Some((0.5, false))), "S 0.5 0 1");
        assert_eq!(status_line(Some((0.35, true))), "S 0.35 1 1");
        assert_eq!(volume_text(0.333_333_34), "0.333");
        assert_eq!(volume_text(0.666_666_7), "0.667");
        assert_eq!(volume_text(0.0004), "0");
        assert_eq!(volume_text(0.9996), "1");
        // Rounded twice, as .NET does: this float is 0.123499997, which is 0.1235 at 7 digits, which is 0.124.
        assert_eq!(volume_text(0.1235), "0.124");
        assert_eq!(volume_text(0.123_45), "0.123");
        // A 5 goes up, not to the even neighbour.
        assert_eq!(volume_text(0.0625), "0.063");
        assert_eq!(volume_text(0.5 / 1024.0), "0");
        assert_eq!(volume_text(-0.0004), "0");
        assert_eq!(volume_text(-0.5), "-0.5");
        assert_eq!(volume_text(16_777_216.0), "16777220");
        assert_eq!(volume_text(f32::NAN), "NaN");
    }

    #[test]
    fn the_next_line_of_bars_is_33_ms_after_the_last_and_a_late_one_is_not_made_up_for() {
        let due = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(next_frame(due, due), due + FRAME);
        assert_eq!(next_frame(due, due + ms(5)), due + FRAME);
        assert_eq!(next_frame(due, due + ms(32)), due + FRAME);
        // Held up for a frame or longer: the next one is a frame from now, not one for every frame that was missed.
        assert_eq!(next_frame(due, due + FRAME), due + 2 * FRAME);
        assert_eq!(next_frame(due, due + ms(500)), due + ms(533));
    }

    fn written(log: &Log<Vec<u8>>) -> Vec<String> {
        String::from_utf8_lossy(&log.to)
            .lines()
            .map(str::to_string)
            .collect()
    }

    const NO_DEVICE: &str = "capture error: Element not found. (0x80070490)";
    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_failure_that_stays_is_written_once() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        // No sound device, tried every two seconds for a day.
        for try_ in 0..43_200 {
            let now = start + 2 * try_ * SECOND;
            log.settle(now);
            log.failure(now, NO_DEVICE, NO_DEVICE);
        }
        assert_eq!(written(&log), [NO_DEVICE]);
    }

    #[test]
    fn every_distinct_failure_is_written_once() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        let in_use = "capture error: The device is in use. (0x8889000A)";
        let scan = "session scan failed: Element not found. (0x80070490)";
        for try_ in 0..100 {
            let now = start + 2 * try_ * SECOND;
            for line in [NO_DEVICE, in_use, scan] {
                log.failure(now, line, line);
            }
        }
        assert_eq!(written(&log), [NO_DEVICE, in_use, scan]);
    }

    #[test]
    fn a_failure_is_new_again_after_30_seconds_without_any() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        log.failure(start, NO_DEVICE, NO_DEVICE);
        log.failure(start + 29 * SECOND, NO_DEVICE, NO_DEVICE);
        // 29 seconds after the last one: still the same trouble.
        log.settle(start + 58 * SECOND);
        log.failure(start + 58 * SECOND, NO_DEVICE, NO_DEVICE);
        assert_eq!(written(&log).len(), 1);
        // A device was there for half a minute and is gone again.
        log.settle(start + 88 * SECOND);
        log.failure(start + 90 * SECOND, NO_DEVICE, NO_DEVICE);
        assert_eq!(written(&log), [NO_DEVICE, NO_DEVICE]);
        // Also when nothing looked at the clock in between.
        log.failure(start + 200 * SECOND, NO_DEVICE, NO_DEVICE);
        assert_eq!(written(&log).len(), 3);
    }

    #[test]
    fn failed_commands_of_one_kind_are_written_once_with_the_first_ones_line() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        for (i, level) in ["0.31", "0.32", "0.33"].iter().enumerate() {
            log.failure(
                start + i as u32 * SECOND,
                "command vol failed: gone (0x88890004)",
                &format!("command 'vol {level}' failed: gone (0x88890004)"),
            );
        }
        log.failure(
            start,
            "command mute failed: gone (0x88890004)",
            "command 'mute 1' failed: gone (0x88890004)",
        );
        assert_eq!(
            written(&log),
            [
                "command 'vol 0.31' failed: gone (0x88890004)",
                "command 'mute 1' failed: gone (0x88890004)"
            ]
        );
    }

    #[test]
    fn a_note_is_not_written_twice_in_a_row() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        let capturing = "capturing 48000 Hz, 2 ch, 32-bit float";
        log.note(capturing);
        log.note(capturing);
        assert_eq!(written(&log), [capturing]);
        // After a failure that was written it says that it is capturing again.
        log.failure(start, NO_DEVICE, NO_DEVICE);
        log.note(capturing);
        assert_eq!(written(&log), [capturing, NO_DEVICE, capturing]);
        // A capture that fails again and again right after it opened: nothing new, nothing written.
        for try_ in 1..100 {
            log.failure(start + 2 * try_ * SECOND, NO_DEVICE, NO_DEVICE);
            log.note(capturing);
        }
        assert_eq!(written(&log).len(), 3);
        log.note("default output changed, reopening capture");
        log.note(capturing);
        assert_eq!(written(&log).len(), 5);
    }

    #[test]
    fn the_list_of_failures_does_not_grow_without_end() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        for i in 0..1000 {
            let line = format!("capture error: {i}");
            log.failure(start, &line, &line);
        }
        assert!(log.told.len() <= 64);
        assert_eq!(written(&log).len(), 1000);
    }

    #[test]
    fn a_log_whose_pipe_is_gone_does_not_panic() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        let mut log = Log::new(Broken);
        log.note("capturing 48000 Hz, 2 ch, 32-bit float");
        log.failure(Instant::now(), NO_DEVICE, NO_DEVICE);
    }
}
