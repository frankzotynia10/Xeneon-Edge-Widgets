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
/// The flag on a captured packet that says it is silence, whatever its bytes say.
const BUFFER_SILENT: u32 = AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;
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

/// Whether something that was last done at `at` is due again at `now`: when more than `every` has passed, or when
/// it was never done.
fn overdue(at: Option<Instant>, now: Instant, every: Duration) -> bool {
    at.is_none_or(|at| now.saturating_duration_since(at) > every)
}

/// How long after a look for the players the next one is due: sooner while none is found.
fn scan_every(player_found: bool) -> Duration {
    if player_found {
        SCAN_WITH_PLAYER
    } else {
        SCAN_WITHOUT_PLAYER
    }
}

/// Whether a session in the volume mixer is a player's. `name_of` gives the name of a running process; it is not
/// asked about process 0, which is the session of Windows' own sounds.
fn is_player(pid: u32, name_of: impl FnOnce(u32) -> Option<String>, names: &[String]) -> bool {
    pid != 0 && name_of(pid).is_some_and(|name| process_matches(names, &name))
}

/// Which of the players' sessions is the most active one, given the state of each: by the script's rule the first
/// one with the highest state (0 inactive, 1 active, 2 expired). None when there is no session.
fn most_active(states: &[i32]) -> Option<usize> {
    let (mut found, mut highest) = (None, -1);
    for (at, &state) in states.iter().enumerate() {
        if state > highest {
            highest = state;
            found = Some(at);
        }
    }
    found
}

/// Takes one captured packet into the samples: `frames` frames in `bytes`, with the flags Windows hands over with
/// them. A packet that is flagged as silent is silence whatever its bytes say, and so is one without bytes.
fn take_packet(samples: &mut Samples, bytes: Option<&[u8]>, frames: usize, flags: u32) {
    let silent = flags & BUFFER_SILENT != 0 || bytes.is_none();
    samples.push(bytes.unwrap_or(&[]), frames, silent);
}

/// The loudest of the players' level meters, and whether one of them could not be read (None). The meters after
/// that one are not read, as in the script.
fn loudest(levels: impl IntoIterator<Item = Option<f32>>) -> (f32, bool) {
    let mut peak = 0f32;
    for level in levels {
        match level {
            Some(level) if level > peak => peak = level,
            Some(_) => {}
            None => return (peak, true),
        }
    }
    (peak, false)
}

/// What a frame writes to stdout.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Bars {
    /// The spectrum of what is playing.
    Spectrum,
    /// One line of empty bars.
    Rest,
    /// Nothing: the empty line is there already.
    Nothing,
}

/// The gate on the bars: they move only while a player itself makes sound.
#[derive(Debug, Default)]
struct Gate {
    /// Whether the last line of bars was the empty one.
    was_silent: bool,
}

impl Gate {
    /// What the next frame writes when the loudest of the players' level meters reads `peak`: the spectrum while
    /// a player makes sound, and one empty line when it stops.
    fn frame(&mut self, peak: f32) -> Bars {
        let silent = peak < SILENT_BELOW;
        let bars = if !silent {
            Bars::Spectrum
        } else if !self.was_silent {
            Bars::Rest
        } else {
            Bars::Nothing
        };
        self.was_silent = silent;
        bars
    }

    /// The capture is gone, and nothing follows the bars for now. True when bars are up: they have to come down
    /// with an empty line.
    fn capture_lost(&mut self) -> bool {
        !std::mem::replace(&mut self.was_silent, true)
    }
}

/// The visualizer's switch, and the capture that only runs while it is on. (`C` is the capture: a plain value in
/// the tests.)
struct Visualizer<C> {
    on: bool,
    capture: Option<C>,
}

impl<C> Visualizer<C> {
    /// On, as the script starts: the capture is opened as soon as there is an output.
    fn new() -> Self {
        Self {
            on: true,
            capture: None,
        }
    }

    /// "vis on" and "vis off". Off lets go of the capture, so that the bridge sleeps; on opens it again at the
    /// next step.
    fn switch(&mut self, on: bool) {
        self.on = on;
        if !on {
            self.capture = None;
        }
    }
}

/// What a command changes in the volume mixer, for every player: the volume to set, and then whether to mute or
/// unmute.
#[derive(Debug, PartialEq, Clone, Copy)]
struct Mix {
    volume: Option<f32>,
    mute: Option<bool>,
}

/// None for a command that leaves the mixer alone.
fn mix(command: Command) -> Option<Mix> {
    match command {
        Command::Vis(_) => None,
        // As the script does: a volume above nothing also unmutes.
        Command::Volume(level) => Some(Mix {
            volume: Some(level),
            mute: (level > 0.0).then_some(false),
        }),
        Command::Mute(muted) => Some(Mix {
            volume: None,
            mute: Some(muted),
        }),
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
                let bytes = if data.is_null() {
                    None
                } else {
                    Some(std::slice::from_raw_parts(data, frames as usize * block))
                };
                take_packet(&mut self.samples, bytes, frames as usize, flags);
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
        let mut states = Vec::new();
        for index in 0..sessions.GetCount()? {
            // One session that is just going away does not spoil the look at the others. (In the script it does.)
            let found = (|| -> windows::core::Result<_> {
                let session: IAudioSessionControl2 = sessions.GetSession(index)?.cast()?;
                if !is_player(session.GetProcessId()?, process_name, names) {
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
            states.push(state);
            players.volumes.push(volume);
            players.meters.push(meter);
        }
        players.volume = most_active(&states).map(|at| players.volumes[at].clone());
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
    vis: Visualizer<Capture>,
    players: Players,
    analyzer: Analyzer,
    gate: Gate,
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
            vis: Visualizer::new(),
            players: Players::default(),
            analyzer: Analyzer::new(),
            gate: Gate::default(),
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
            let every = scan_every(self.players.volume.is_some());
            if overdue(self.scanned_at, now, every) {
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
        if self.vis.capture.is_some() && now >= self.frame_at {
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
        if !overdue(Some(self.output_checked_at), now, OUTPUT_CHECK) {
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
        if !self.vis.on {
            return Ok(());
        }
        let Some(output) = &self.output else {
            return Ok(());
        };
        let drained = match &mut self.vis.capture {
            Some(capture) => capture.drain(),
            None => Capture::open(output).map(|capture| {
                self.log.note(&capture.samples.format().describe());
                self.vis.capture = Some(capture);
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
        if self.vis.capture.take().is_some() && self.gate.capture_lost() {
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
        let Some(capture) = &self.vis.capture else {
            return Ok(());
        };
        let levels = self.players.meters.iter().map(|meter| {
            // SAFETY: a plain COM call on a live object.
            unsafe { meter.GetPeakValue() }.ok()
        });
        let (peak, gone) = loudest(levels);
        if gone {
            // A player is gone: they are looked for again within two seconds.
            self.players.meters.clear();
            self.players.volume = None;
        }
        match self.gate.frame(peak) {
            Bars::Spectrum => {
                let bars = self.analyzer.bars(&capture.samples, self.options.bands);
                self.bars(&bars)
            }
            Bars::Rest => self.bars(&"0".repeat(self.options.bands)),
            Bars::Nothing => Ok(()),
        }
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
            if let Command::Vis(on) = command {
                // Only the capture is let go of. The output and the players are not: the volume goes on.
                self.vis.switch(on);
            }
            let Some(mix) = mix(command) else {
                return Ok(false);
            };
            for volume in &self.players.volumes {
                // SAFETY: plain COM calls on a live object; the context outlives them.
                unsafe {
                    if let Some(level) = mix.volume {
                        volume.SetMasterVolume(level, &self.context)?;
                    }
                    if let Some(muted) = mix.mute {
                        volume.SetMute(muted, &self.context)?;
                    }
                }
            }
            Ok(true)
        });
        match done {
            // What a command did to the mixer is reported at once, not at the next look.
            Ok(true) => self.report(now),
            Ok(false) => Ok(()),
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
        let mut next = if self.vis.capture.is_some() {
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

    // The numbers the bridge runs on are the script's. Each one is here with the script's own line
    // (apple-music-edge/helper/audio.ps1), so that one that drifts is caught.
    #[test]
    fn the_timings_and_levels_are_the_scripts() {
        let ms = Duration::from_millis;
        // if (frame.ElapsedMilliseconds >= 33) {
        assert_eq!(FRAME, ms(33));
        // // shared mode, loopback, 200 ms buffer
        // Marshal.ThrowExceptionForHR(client.Initialize(0, 0x00020000, 2000000, 0, fmt, IntPtr.Zero));
        assert_eq!(AUDCLNT_SHAREMODE_SHARED.0, 0);
        assert_eq!(AUDCLNT_STREAMFLAGS_LOOPBACK, 0x0002_0000);
        assert_eq!(CAPTURE_BUFFER, 2_000_000);
        // In Windows' units of 100 ns that is 200 ms: six frames' worth, so a step that is held up loses nothing.
        assert_eq!(Duration::from_nanos(CAPTURE_BUFFER as u64 * 100), ms(200));
        // bool silent = peak < 0.0005f;
        assert_eq!(SILENT_BELOW, 0.0005);
        // bool silentBuf = (flags & 2) != 0;
        assert_eq!(BUFFER_SILENT, 2);
        // if (deviceCheck.ElapsedMilliseconds > 3000) {
        assert_eq!(OUTPUT_CHECK, ms(3000));
        // Err("capture error: " + e.Message); CloseCapture(); Thread.Sleep(2000);
        assert_eq!(RETRY, ms(2000));
        // if ((DateTime.Now - lastSessionScan).TotalMilliseconds > (appVolume == null ? 2000 : 10000)) ScanSessions();
        assert_eq!(SCAN_WITHOUT_PLAYER, ms(2000));
        assert_eq!(SCAN_WITH_PLAYER, ms(10000));
        // IMMDevice d; enumerator.GetDefaultAudioEndpoint(0, 1, out d);
        assert_eq!((eRender.0, eMultimedia.0), (0, 1));
        // Marshal.ThrowExceptionForHR(device.Activate(ref iidClient, 23, IntPtr.Zero, out o));
        assert_eq!(CLSCTX_ALL.0, 23);
    }

    #[test]
    fn the_players_are_looked_for_every_2_seconds_until_one_is_found_and_every_10_seconds_after() {
        let scanned = Instant::now();
        let ms = Duration::from_millis;
        let due = |after: Duration, player_found: bool| {
            overdue(Some(scanned), scanned + after, scan_every(player_found))
        };
        // No player yet: Apple Music may be opened any moment.
        assert!(!due(ms(0), false));
        assert!(!due(ms(1999), false));
        // The script's rule is "more than": not yet at two seconds sharp.
        assert!(!due(ms(2000), false));
        assert!(due(ms(2001), false));
        // With a player: a second one, or a player that was restarted, is found within ten seconds.
        assert!(!due(ms(2001), true));
        assert!(!due(ms(10_000), true));
        assert!(due(ms(10_001), true));
        assert!(due(ms(60_000), true));
        // Never looked, as at the start and on a new output: at once.
        assert!(overdue(None, scanned, scan_every(false)));
        assert!(overdue(None, scanned, scan_every(true)));
        // A clock that reads earlier than the last look does not count as time gone by.
        assert!(!overdue(
            Some(scanned + ms(500)),
            scanned,
            scan_every(false)
        ));
    }

    #[test]
    fn the_default_output_is_checked_every_3_seconds() {
        let checked = Instant::now();
        let ms = Duration::from_millis;
        assert!(!overdue(Some(checked), checked + ms(2999), OUTPUT_CHECK));
        assert!(!overdue(Some(checked), checked + ms(3000), OUTPUT_CHECK));
        assert!(overdue(Some(checked), checked + ms(3001), OUTPUT_CHECK));
    }

    #[test]
    fn a_session_is_a_players_when_its_process_has_one_of_the_names() {
        let apple = names(&["AppleMusic", "iTunes"]);
        let running = |pid: u32| match pid {
            100 => Some("AppleMusic".to_string()),
            200 => Some("msedge".to_string()),
            300 => Some("itunes".to_string()),
            // Gone by the time it is asked about.
            _ => None,
        };
        assert!(is_player(100, running, &apple));
        assert!(!is_player(200, running, &apple));
        assert!(is_player(300, running, &apple));
        assert!(!is_player(400, running, &apple));
        assert!(!is_player(100, running, &names(&["no-such-player-xyz"])));
        // 0 is the session of Windows' own sounds: nobody's, and no process is looked up for it.
        let never = |_: u32| -> Option<String> { panic!("process 0 must not be looked up") };
        assert!(!is_player(0, never, &apple));
        // Not even when the idle process, which has that number, would match.
        assert!(!is_player(0, |_| Some("AppleMusic".into()), &apple));
    }

    #[test]
    fn the_volume_shown_is_that_of_the_first_session_with_the_highest_state() {
        // 0 inactive, 1 active, 2 expired.
        assert_eq!(most_active(&[]), None);
        assert_eq!(most_active(&[0]), Some(0));
        assert_eq!(most_active(&[1]), Some(0));
        assert_eq!(most_active(&[0, 1]), Some(1));
        assert_eq!(most_active(&[1, 0]), Some(0));
        // Two of a kind: the first, as in the script (if (st > bestState) { bestState = st; foundVol = ... }).
        assert_eq!(most_active(&[0, 0]), Some(0));
        assert_eq!(most_active(&[1, 1]), Some(0));
        assert_eq!(most_active(&[0, 1, 1]), Some(1));
        assert_eq!(most_active(&[0, 1, 0, 1, 0]), Some(1));
        // The script's rule takes an expired session over an active one.
        assert_eq!(most_active(&[1, 2, 1, 2]), Some(1));
        assert_eq!(most_active(&[2, 1, 0]), Some(0));
    }

    const STEREO_FLOAT: Format = Format {
        sample_rate: 48000,
        channels: 2,
        bits: 32,
        float: true,
        block_align: 8,
    };

    /// 4096 frames of a 1 kHz tone at full level, as 32-bit float stereo.
    fn tone() -> Vec<u8> {
        let mut bytes = Vec::new();
        for frame in 0..4096 {
            let level = (frame as f32 * 1000.0 * std::f32::consts::TAU / 48000.0).sin();
            bytes.extend_from_slice(&level.to_le_bytes());
            bytes.extend_from_slice(&level.to_le_bytes());
        }
        bytes
    }

    /// The bars after one packet of the tone that came with `flags`.
    fn bars_after_a_packet(bytes: Option<&[u8]>, flags: u32) -> String {
        let mut samples = Samples::new(STEREO_FLOAT);
        take_packet(&mut samples, bytes, 4096, flags);
        Analyzer::new().bars(&samples, 16)
    }

    #[test]
    fn a_packet_that_windows_flags_as_silent_is_silence_whatever_its_bytes_say() {
        let tone = tone();
        let empty = "0".repeat(16);
        // AUDCLNT_BUFFERFLAGS: 1 = a gap before this packet, 2 = silent, 4 = its timestamp is off.
        for flags in [0, 1, 4, 5] {
            assert_ne!(bars_after_a_packet(Some(&tone), flags), empty, "{flags}");
            assert_eq!(
                bars_after_a_packet(Some(&tone), flags),
                bars_after_a_packet(Some(&tone), 0),
                "{flags}"
            );
        }
        // The bytes of a silent packet are whatever was in the buffer before: they must not be read as sound.
        for flags in [2, 3, 6, 7] {
            assert_eq!(bars_after_a_packet(Some(&tone), flags), empty, "{flags}");
        }
        // A packet without bytes is silence too, with or without the flag.
        assert_eq!(bars_after_a_packet(None, 0), empty);
        assert_eq!(bars_after_a_packet(None, 2), empty);
    }

    #[test]
    fn a_silent_packet_still_moves_the_sound_before_it_along() {
        // The tone, then as many frames again that are flagged as silent: the ring's newest 4096 samples are silence.
        let tone = tone();
        let mut samples = Samples::new(STEREO_FLOAT);
        take_packet(&mut samples, Some(&tone), 4096, 0);
        take_packet(&mut samples, Some(&tone), 4096, 2);
        assert_eq!(Analyzer::new().bars(&samples, 16), "0".repeat(16));
    }

    #[test]
    fn the_loudest_meter_counts_and_one_that_cannot_be_read_ends_the_look() {
        assert_eq!(loudest([]), (0.0, false));
        assert_eq!(loudest([Some(0.0)]), (0.0, false));
        assert_eq!(loudest([Some(0.25)]), (0.25, false));
        // Apple Music has several sessions, and it is not always the first that plays.
        assert_eq!(loudest([Some(0.0), Some(0.5), Some(0.25)]), (0.5, false));
        assert_eq!(loudest([Some(0.5), Some(0.0)]), (0.5, false));
        // A player is gone: what was read up to it counts, and the meters after it are not read (the script's
        // foreach ends at the exception).
        assert_eq!(loudest([None]), (0.0, true));
        assert_eq!(loudest([Some(0.25), None]), (0.25, true));
        let mut read = 0;
        let levels = [Some(0.25), None, Some(0.75), Some(1.0)];
        assert_eq!(
            loudest(levels.into_iter().inspect(|_| read += 1)),
            (0.25, true)
        );
        assert_eq!(read, 2);
    }

    #[test]
    fn the_bars_move_only_while_a_player_makes_sound() {
        let mut gate = Gate::default();
        // A player plays: the spectrum, frame after frame.
        assert_eq!(gate.frame(0.3), Bars::Spectrum);
        assert_eq!(gate.frame(1.0), Bars::Spectrum);
        assert_eq!(gate.frame(0.02), Bars::Spectrum);
        // It stops: one line of empty bars, and nothing after that, whatever else plays on the PC.
        assert_eq!(gate.frame(0.0), Bars::Rest);
        assert_eq!(gate.frame(0.0), Bars::Nothing);
        assert_eq!(gate.frame(0.0001), Bars::Nothing);
        // It plays again.
        assert_eq!(gate.frame(0.2), Bars::Spectrum);
        assert_eq!(gate.frame(0.0), Bars::Rest);
        assert_eq!(gate.frame(0.0), Bars::Nothing);
    }

    #[test]
    fn a_player_is_silent_below_a_level_of_0_0005() {
        let first = |peak: f32| Gate::default().frame(peak);
        // The script: bool silent = peak < 0.0005f;
        assert_eq!(first(0.0), Bars::Rest);
        assert_eq!(first(0.0004), Bars::Rest);
        assert_eq!(first(0.000_499), Bars::Rest);
        assert_eq!(first(0.0005), Bars::Spectrum);
        assert_eq!(first(0.000_501), Bars::Spectrum);
        // A quiet passage is sound: -60 dB and -46 dB.
        assert_eq!(first(0.001), Bars::Spectrum);
        assert_eq!(first(0.005), Bars::Spectrum);
        assert_eq!(first(1.0), Bars::Spectrum);
    }

    #[test]
    fn without_a_player_making_sound_the_first_frame_is_one_line_of_empty_bars() {
        // As the script starts (wasSilent = false): the widget gets its empty bars once.
        let mut gate = Gate::default();
        assert_eq!(gate.frame(0.0), Bars::Rest);
        assert_eq!(gate.frame(0.0), Bars::Nothing);
    }

    #[test]
    fn bars_that_are_up_come_down_once_when_the_capture_is_lost() {
        let mut gate = Gate::default();
        gate.frame(0.3);
        assert!(gate.capture_lost());
        // They are down now: not again for the next failure, nor when the player turns out to be silent.
        assert!(!gate.capture_lost());
        assert_eq!(gate.frame(0.0), Bars::Nothing);
        // Lost while the bars were resting: nothing to bring down.
        let mut gate = Gate::default();
        gate.frame(0.3);
        gate.frame(0.0);
        assert!(!gate.capture_lost());
        // And with a new capture the bars move again as soon as the player makes sound.
        assert_eq!(gate.frame(0.3), Bars::Spectrum);
    }

    #[test]
    fn vis_off_lets_go_of_the_capture_and_vis_on_does_not_bring_one() {
        // The visualizer is on from the start, as in the script, with nothing captured yet.
        let mut vis = Visualizer::<&str>::new();
        assert!(vis.on);
        assert_eq!(vis.capture, None);
        vis.capture = Some("capture");
        // On while it is on: the capture stays.
        vis.switch(true);
        assert!(vis.on);
        assert_eq!(vis.capture, Some("capture"));
        // Off: the capture goes, so that the bridge sleeps.
        vis.switch(false);
        assert!(!vis.on);
        assert_eq!(vis.capture, None);
        vis.switch(false);
        assert_eq!((vis.on, vis.capture), (false, None));
        // On again: only the switch. The capture is opened by the next step.
        vis.switch(true);
        assert_eq!((vis.on, vis.capture), (true, None));
    }

    #[test]
    fn vis_off_stops_the_capture_itself() {
        // What stops a capture is letting go of it (Capture's Drop).
        struct Running<'a>(&'a std::cell::Cell<bool>);
        impl Drop for Running<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let running = std::cell::Cell::new(true);
        let mut vis = Visualizer::new();
        vis.capture = Some(Running(&running));
        vis.switch(true);
        assert!(running.get());
        vis.switch(false);
        assert!(!running.get());
    }

    #[test]
    fn the_vis_lines_from_stdin_work_the_switch() {
        // These lines open no sound device and touch no volume. No player is looked for either.
        let now = Instant::now();
        let options = parse(&["--process-match", "no-such-player-xyz"]).unwrap();
        let mut bridge = Bridge::new(options, now);
        assert!(bridge.vis.on);
        bridge.command("vis off\n", now).unwrap();
        assert!(!bridge.vis.on);
        // A line that is no command changes nothing.
        bridge.command("play\n", now).unwrap();
        assert!(!bridge.vis.on);
        bridge.command("vis on\r\n", now).unwrap();
        assert!(bridge.vis.on);
        assert!(bridge.vis.capture.is_none());
    }

    #[test]
    fn a_volume_above_nothing_also_unmutes() {
        let volume = |level: f32| mix(Command::Volume(level));
        // The script: av.SetMasterVolume(v, ref ctx); if (v > 0) av.SetMute(false, ref ctx);
        for level in [0.35, 1.0, 0.001, f32::MIN_POSITIVE] {
            assert_eq!(
                volume(level),
                Some(Mix {
                    volume: Some(level),
                    mute: Some(false)
                }),
                "{level}"
            );
        }
        // Down to nothing: whether it is muted stays as it is.
        assert_eq!(
            volume(0.0),
            Some(Mix {
                volume: Some(0.0),
                mute: None
            })
        );
    }

    #[test]
    fn mute_leaves_the_volume_alone_and_vis_leaves_the_mixer_alone() {
        for muted in [true, false] {
            assert_eq!(
                mix(Command::Mute(muted)),
                Some(Mix {
                    volume: None,
                    mute: Some(muted)
                })
            );
        }
        assert_eq!(mix(Command::Vis(true)), None);
        assert_eq!(mix(Command::Vis(false)), None);
    }

    #[test]
    fn what_a_line_from_stdin_does_to_the_mixer() {
        let does = |line: &str| match parse_command(line) {
            Some(Ok(command)) => mix(command).map(|mix| (mix.volume, mix.mute)),
            _ => None,
        };
        assert_eq!(does("vol 0.35\n"), Some((Some(0.35), Some(false))));
        assert_eq!(does("vol 7"), Some((Some(1.0), Some(false))));
        assert_eq!(does("vol 0"), Some((Some(0.0), None)));
        assert_eq!(does("vol -3"), Some((Some(0.0), None)));
        assert_eq!(does("mute 1"), Some((None, Some(true))));
        assert_eq!(does("mute 0"), Some((None, Some(false))));
        for line in ["vis on", "vis off", "vol abc", "play", ""] {
            assert_eq!(does(line), None, "{line:?}");
        }
    }

    fn written(log: &Log<Vec<u8>>) -> Vec<String> {
        String::from_utf8_lossy(&log.to)
            .lines()
            .map(str::to_string)
            .collect()
    }

    const NO_DEVICE: &str = "capture error: Element not found. (0x80070490)";
    // Windows has no text for its sound errors: they go by their names (failure.rs).
    const IN_USE: &str = "capture error: AUDCLNT_E_DEVICE_IN_USE (0x8889000A)";
    const UNPLUGGED: &str = "AUDCLNT_E_DEVICE_INVALIDATED (0x88890004)";

    #[test]
    fn the_sample_lines_are_what_a_failed_call_to_windows_gives() {
        use windows::Win32::Media::Audio::{AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_DEVICE_IN_USE};
        // As the loop does it: the call's error becomes a Failure, and the line is made from that.
        let why = |code: windows::core::HRESULT| {
            let Failure(why) = windows::core::Error::from(code).into();
            why
        };
        assert_eq!(
            format!("capture error: {}", why(AUDCLNT_E_DEVICE_IN_USE)),
            IN_USE
        );
        assert_eq!(why(AUDCLNT_E_DEVICE_INVALIDATED), UNPLUGGED);
        // A device unplugged while it is read: never "capture error:  (0x88890004)".
        assert_eq!(
            format!("capture error: {}", why(AUDCLNT_E_DEVICE_INVALIDATED)),
            "capture error: AUDCLNT_E_DEVICE_INVALIDATED (0x88890004)"
        );
    }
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
        let scan = "session scan failed: Element not found. (0x80070490)";
        for try_ in 0..100 {
            let now = start + 2 * try_ * SECOND;
            for line in [NO_DEVICE, IN_USE, scan] {
                log.failure(now, line, line);
            }
        }
        assert_eq!(written(&log), [NO_DEVICE, IN_USE, scan]);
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
                &format!("command vol failed: {UNPLUGGED}"),
                &format!("command 'vol {level}' failed: {UNPLUGGED}"),
            );
        }
        log.failure(
            start,
            &format!("command mute failed: {UNPLUGGED}"),
            &format!("command 'mute 1' failed: {UNPLUGGED}"),
        );
        assert_eq!(
            written(&log),
            [
                "command 'vol 0.31' failed: AUDCLNT_E_DEVICE_INVALIDATED (0x88890004)",
                "command 'mute 1' failed: AUDCLNT_E_DEVICE_INVALIDATED (0x88890004)"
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
