// edge-native smtc [--app-match <names>]
// Bridge to Windows' media session API (SMTC) for the Apple Music Edge helper, like apple-music-edge/helper/smtc.ps1.
// Writes one JSON line to stdout whenever the player's session changes.
// Reads commands from stdin, one per line: play, pause, toggle, next, prev, seek <seconds>.
//
// The thread that calls run() owns all state and makes every WinRT call. Windows' change events and the stdin
// reader only put a message in its channel, so nothing is shared and nothing needs a lock.

use std::io::{self, BufRead};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{RuntimeType, HSTRING};
use windows::Foundation::{
    AsyncActionCompletedHandler, AsyncOperationCompletedHandler, IAsyncAction, IAsyncOperation,
    PropertyType, PropertyValue, TypedEventHandler,
};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapEncoder, BitmapInterpolationMode, BitmapPixelFormat,
    BitmapPropertySet, BitmapTransform, BitmapTypedValue, ColorManagementMode, ExifOrientationMode,
};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
};
use windows::Storage::Streams::{
    DataReader, IRandomAccessStreamReference, InMemoryRandomAccessStream,
};

use crate::text::{base64, push_json_string, seconds};
use crate::{try_write_line, write_line};

const DEFAULT_APP_MATCH: &str = "AppleMusic|iTunes|apple-music-rust";

/// No WinRT call may hold up the bridge for longer: a player that never answers is given up on.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const TIMED_OUT: &str = "WinRT call timed out";
/// Windows says when something changed, so this is only a safety net. It prints nothing when nothing changed.
const SAFETY_NET: Duration = Duration::from_secs(5);
/// A change is read this long after Windows reports it: a player reports a new track in several steps.
const SETTLE: Duration = Duration::from_millis(50);
/// A look after every command, for a player that is slow to report what the command did.
const AFTER_COMMAND: Duration = Duration::from_millis(400);
/// How long the process may go on after stdin closed, whatever the main thread is waiting for.
const EXIT_GRACE: Duration = Duration::from_millis(250);

const ART_SIZE: u32 = 400;
const ART_QUALITY: f32 = 0.88;
/// Apple Music sometimes publishes the title before the artwork: a failed read is repeated once after this long.
const ART_SECOND_LOOK: Duration = Duration::from_millis(400);
/// apple-music-rust hands over a web address, which can be slow. Only two more tries: a failed one can hold up
/// the buttons.
const ART_RETRIES: u8 = 2;
const ART_RETRY_GAP: Duration = Duration::from_secs(2);

/// Parses the arguments after `smtc` into the names to look for. Pure: no WinRT calls.
pub fn parse_args<I: Iterator<Item = String>>(mut args: I) -> Result<Vec<String>, String> {
    let mut names = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--app-match" if names.is_some() => return Err("--app-match was given twice".into()),
            "--app-match" => match args.next() {
                Some(value) => names = Some(parse_names(&value)?),
                None => return Err("--app-match needs the names to look for".into()),
            },
            other => return Err(format!("unexpected argument \"{other}\" after smtc")),
        }
    }
    names.map_or_else(|| parse_names(DEFAULT_APP_MATCH), Ok)
}

/// Plain names separated by "|". Unlike smtc.ps1's -AppMatch this is not a regular expression.
fn parse_names(value: &str) -> Result<Vec<String>, String> {
    let names: Vec<String> = value.split('|').map(str::to_string).collect();
    if names.iter().any(String::is_empty) {
        // An empty name would be part of every player's ID.
        return Err(format!("--app-match \"{value}\" has an empty name"));
    }
    Ok(names)
}

/// Whether a player's ID (its SourceAppUserModelId) contains one of the names, whatever the case.
fn app_matches(names: &[String], app: &str) -> bool {
    let app = app.to_lowercase();
    names.iter().any(|name| app.contains(&name.to_lowercase()))
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum PlayerCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Prev,
    /// The position to go to, in Windows' 100 ns ticks.
    Seek(i64),
}

/// A line from stdin. None when it is not a command (such a line is ignored), Err for a seek without a usable number.
fn parse_command(line: &str) -> Option<Result<PlayerCommand, String>> {
    let line = line.trim();
    let (verb, argument) = line.split_once(' ').unwrap_or((line, ""));
    Some(Ok(match verb.to_ascii_lowercase().as_str() {
        "play" => PlayerCommand::Play,
        "pause" => PlayerCommand::Pause,
        "toggle" => PlayerCommand::Toggle,
        "next" => PlayerCommand::Next,
        "prev" => PlayerCommand::Prev,
        "seek" => return Some(seek_ticks(argument).map(PlayerCommand::Seek)),
        _ => return None,
    }))
}

/// Seconds, written with "." as the decimal point, as 100 ns ticks.
fn seek_ticks(argument: &str) -> Result<i64, String> {
    let argument = argument.trim();
    let ticks = match argument.parse::<f64>() {
        Ok(seconds) if seconds.is_finite() => (seconds * 1e7).round(),
        _ => return Err(format!("\"{argument}\" is not a number of seconds")),
    };
    // Everything below 2^63 fits; the cast would quietly cap anything larger.
    if ticks.abs() >= 9.2e18 {
        return Err(format!("{argument} seconds is out of range"));
    }
    Ok(ticks as i64)
}

/// What a player reports about itself.
#[derive(Debug, PartialEq, Clone)]
struct Playing {
    app: String,
    title: String,
    artist: String,
    album: String,
    status: i32,
    can_next: bool,
    can_prev: bool,
    /// 100 ns ticks.
    position: i64,
    /// 100 ns ticks: the end of the timeline minus its start.
    duration: i64,
    /// When the player last reported its position, in Unix milliseconds.
    updated_at: i64,
}

impl Playing {
    /// Tells one track from the next.
    fn track_key(&self) -> String {
        format!("{}|{}|{}", self.title, self.artist, self.album)
    }
}

/// The name of a GlobalSystemMediaTransportControlsSessionPlaybackStatus value.
fn status_name(status: i32) -> String {
    match status {
        0 => "Closed".into(),
        1 => "Opened".into(),
        2 => "Changing".into(),
        3 => "Stopped".into(),
        4 => "Playing".into(),
        5 => "Paused".into(),
        other => other.to_string(),
    }
}

/// The artwork field of a state line.
#[derive(Debug, PartialEq, Clone, Copy)]
enum ArtField<'a> {
    /// The artwork did not change: the line has no art field.
    Unchanged,
    /// The new track has no artwork.
    None,
    Url(&'a str),
}

/// One line for the Node helper (onBridgeState in apple-music-edge/helper/index.js). `playing` is None when no
/// player is found.
fn state_line(playing: Option<&Playing>, art: ArtField) -> String {
    let Some(p) = playing else {
        return r#"{"type":"state","active":false}"#.into();
    };
    let mut line = String::from(r#"{"type":"state","active":true"#);
    let mut text = |name: &str, value: &str| {
        line.push_str(&format!(",\"{name}\":"));
        push_json_string(&mut line, value);
    };
    text("app", &p.app);
    text("title", &p.title);
    text("artist", &p.artist);
    text("album", &p.album);
    text("status", &status_name(p.status));
    text("trackKey", &p.track_key());
    line.push_str(&format!(
        ",\"canNext\":{},\"canPrev\":{},\"position\":{},\"duration\":{},\"updatedAt\":{}",
        p.can_next,
        p.can_prev,
        seconds(p.position),
        seconds(p.duration),
        p.updated_at
    ));
    match art {
        ArtField::Unchanged => {}
        ArtField::None => line.push_str(",\"art\":null"),
        ArtField::Url(url) => {
            line.push_str(",\"art\":");
            push_json_string(&mut line, url);
        }
    }
    line.push('}');
    line
}

/// Whether a line goes out: when it differs from the last one sent (both without the artwork), or when the
/// artwork changed. The first one always goes out.
fn should_send(last: Option<&str>, line: &str, art_changed: bool) -> bool {
    art_changed || last != Some(line)
}

/// The artwork is scaled to a square of this size, also when it isn't one: that is what smtc.ps1 does.
fn art_side(width: u32, height: u32) -> u32 {
    width.max(height).min(ART_SIZE)
}

/// The rule for trying again when a track's artwork did not come with the track.
#[derive(Debug, PartialEq, Clone, Copy)]
struct ArtRetry {
    tries: u8,
    not_before: Instant,
}

impl ArtRetry {
    fn after_track_change(now: Instant) -> Self {
        Self {
            tries: 0,
            not_before: now + ART_RETRY_GAP,
        }
    }

    fn wanted(&self, has_art: bool, offered: bool) -> bool {
        !has_art && offered && self.tries < ART_RETRIES
    }

    /// Whether to read the thumbnail again now: the track still has no artwork, a thumbnail is offered, a try is
    /// left and the last one is long enough ago.
    fn due(&self, has_art: bool, offered: bool, now: Instant) -> bool {
        self.wanted(has_art, offered) && now >= self.not_before
    }

    /// When the main loop has to wake up for the next try, if one is still to come.
    fn wake_at(&self, has_art: bool, offered: bool) -> Option<Instant> {
        self.wanted(has_art, offered).then_some(self.not_before)
    }

    fn tried(&mut self, now: Instant) {
        self.tries += 1;
        self.not_before = now + ART_RETRY_GAP;
    }
}

/// Why something did not work, for stderr.
#[derive(Debug, PartialEq)]
struct Failure(String);

impl From<windows::core::Error> for Failure {
    fn from(error: windows::core::Error) -> Self {
        // A call that hands back nothing comes through as an error without a code.
        if error.code().is_ok() {
            return Self("Windows returned nothing".into());
        }
        let message = error.message().replace(['\r', '\n'], " ");
        Self(format!("{} (0x{:08X})", message.trim(), error.code().0))
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self(why)
    }
}

/// Waits for a WinRT call to finish, but not for longer than CALL_TIMEOUT.
fn wait<T: RuntimeType + 'static>(
    operation: windows::core::Result<IAsyncOperation<T>>,
) -> Result<T, Failure> {
    wait_for(&operation?, CALL_TIMEOUT)
}

fn wait_for<T: RuntimeType + 'static>(
    operation: &IAsyncOperation<T>,
    timeout: Duration,
) -> Result<T, Failure> {
    let (done, finished) = mpsc::channel();
    // Windows calls the handler right away when the call has already finished.
    operation.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = done.send(());
        Ok(())
    }))?;
    if finished.recv_timeout(timeout) == Err(RecvTimeoutError::Timeout) {
        let _ = operation.Cancel();
        return Err(Failure(TIMED_OUT.into()));
    }
    Ok(operation.GetResults()?)
}

/// The same for a call without a result.
fn wait_for_action(action: &IAsyncAction, timeout: Duration) -> Result<(), Failure> {
    let (done, finished) = mpsc::channel();
    action.SetCompleted(&AsyncActionCompletedHandler::new(move |_, _| {
        let _ = done.send(());
        Ok(())
    }))?;
    if finished.recv_timeout(timeout) == Err(RecvTimeoutError::Timeout) {
        let _ = action.Cancel();
        return Err(Failure(TIMED_OUT.into()));
    }
    Ok(action.GetResults()?)
}

/// The thumbnail as a small JPEG in a data URL, or None when there is none. A failure goes to stderr.
fn read_artwork(thumbnail: &IRandomAccessStreamReference) -> Option<String> {
    match encode_artwork(thumbnail) {
        Ok(art) => art,
        Err(Failure(why)) => {
            write_line(io::stderr(), &format!("artwork failed: {why}"));
            None
        }
    }
}

/// Apple Music hands over ~800 KB artwork; Windows' own imaging shrinks it so the widget gets a small JPEG.
fn encode_artwork(thumbnail: &IRandomAccessStreamReference) -> Result<Option<String>, Failure> {
    let source = wait(thumbnail.OpenReadAsync())?;
    if source.Size()? == 0 {
        return Ok(None);
    }
    let decoder = wait(BitmapDecoder::CreateAsync(&source))?;
    let side = art_side(decoder.PixelWidth()?, decoder.PixelHeight()?);
    if side == 0 {
        return Err(Failure("the image is empty".into()));
    }
    let scale = BitmapTransform::new()?;
    scale.SetScaledWidth(side)?;
    scale.SetScaledHeight(side)?;
    scale.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    let pixels = wait(decoder.GetPixelDataTransformedAsync(
        BitmapPixelFormat::Bgra8,
        BitmapAlphaMode::Straight,
        &scale,
        ExifOrientationMode::IgnoreExifOrientation,
        ColorManagementMode::DoNotColorManage,
    ))?
    .DetachPixelData()?;

    let jpeg = InMemoryRandomAccessStream::new()?;
    let options = BitmapPropertySet::new()?;
    let quality = BitmapTypedValue::Create(
        &PropertyValue::CreateSingle(ART_QUALITY)?,
        PropertyType::Single,
    )?;
    options.Insert(&HSTRING::from("ImageQuality"), &quality)?;
    let encoder = wait(BitmapEncoder::CreateWithEncodingOptionsAsync(
        BitmapEncoder::JpegEncoderId()?,
        &jpeg,
        &options,
    ))?;
    // JPEG has no transparency: the alpha channel is dropped.
    encoder.SetPixelData(
        BitmapPixelFormat::Bgra8,
        BitmapAlphaMode::Ignore,
        side,
        side,
        96.0,
        96.0,
        &pixels,
    )?;
    wait_for_action(&encoder.FlushAsync()?, CALL_TIMEOUT)?;

    let size = u32::try_from(jpeg.Size()?).map_err(|_| "the JPEG is too large".to_string())?;
    let reader = DataReader::CreateDataReader(&jpeg.GetInputStreamAt(0)?)?;
    let loaded = wait(reader.LoadAsync(size))?;
    let mut bytes = vec![0u8; loaded.min(size) as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(Some(format!("data:image/jpeg;base64,{}", base64(&bytes))))
}

enum Message {
    /// A line from stdin.
    Line(String),
    /// stdin is closed: the Node helper is gone or wants the bridge to stop.
    StdinClosed,
    /// Windows reports that the players, or something about the player being shown, changed.
    Changed,
}

/// Makes the handlers for Windows' change events. However many events come in while the main thread is busy,
/// only one message waits in its channel.
#[derive(Clone)]
struct Notifier {
    to_main: Sender<Message>,
    waiting: Arc<AtomicBool>,
}

impl Notifier {
    fn handler<S: RuntimeType + 'static, A: RuntimeType + 'static>(
        &self,
    ) -> TypedEventHandler<S, A> {
        let notifier = self.clone();
        // Windows calls this on a thread of its own.
        TypedEventHandler::new(move |_, _| {
            if !notifier.waiting.swap(true, Ordering::SeqCst) {
                let _ = notifier.to_main.send(Message::Changed);
            }
            Ok(())
        })
    }
}

/// The player being shown, with the change events it is watched through. Dropping it removes the handlers.
struct Watched {
    session: Session,
    media: Option<i64>,
    playback: Option<i64>,
    timeline: Option<i64>,
}

impl Watched {
    fn new(session: &Session, notifier: &Notifier) -> windows::core::Result<Self> {
        // When a later one fails, dropping `watched` removes the ones before it.
        let mut watched = Self {
            session: session.clone(),
            media: None,
            playback: None,
            timeline: None,
        };
        watched.media = Some(session.MediaPropertiesChanged(&notifier.handler())?);
        watched.playback = Some(session.PlaybackInfoChanged(&notifier.handler())?);
        watched.timeline = Some(session.TimelinePropertiesChanged(&notifier.handler())?);
        Ok(watched)
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if let Some(token) = self.media {
            let _ = self.session.RemoveMediaPropertiesChanged(token);
        }
        if let Some(token) = self.playback {
            let _ = self.session.RemovePlaybackInfoChanged(token);
        }
        if let Some(token) = self.timeline {
            let _ = self.session.RemoveTimelinePropertiesChanged(token);
        }
    }
}

struct Bridge {
    manager: SessionManager,
    names: Vec<String>,
    notifier: Notifier,
    watched: Option<Watched>,
    /// The track the artwork below belongs to.
    track: Option<String>,
    art: Option<String>,
    /// Whether the player offered a thumbnail when it was last asked.
    art_offered: bool,
    art_retry: ArtRetry,
    /// The last line sent, without its artwork.
    last_line: Option<String>,
    /// The last failed read, so that one that keeps failing is reported once.
    last_failure: Option<String>,
}

impl Bridge {
    fn start(names: &[String], to_main: Sender<Message>) -> Result<Self, Failure> {
        windows::core::init_mta()?;
        let manager = wait(SessionManager::RequestAsync())?;
        let notifier = Notifier {
            to_main,
            waiting: Arc::new(AtomicBool::new(false)),
        };
        // Never removed: it is needed for as long as the process runs.
        manager.SessionsChanged(&notifier.handler())?;
        Ok(Self {
            manager,
            names: names.to_vec(),
            notifier,
            watched: None,
            track: None,
            art: None,
            art_offered: false,
            art_retry: ArtRetry::after_track_change(Instant::now()),
            last_line: None,
            last_failure: None,
        })
    }

    /// The first player Windows lists whose ID has one of the names in it.
    fn find_session(&self) -> Result<Option<Session>, Failure> {
        let sessions = self.manager.GetSessions()?;
        for index in 0..sessions.Size()? {
            // One that is just closing can't be asked for its ID any more.
            let Ok(session) = sessions.GetAt(index) else {
                continue;
            };
            let Ok(app) = session.SourceAppUserModelId() else {
                continue;
            };
            if app_matches(&self.names, &app.to_string_lossy()) {
                return Ok(Some(session));
            }
        }
        Ok(None)
    }

    /// Passes a line from stdin on to the player. Without a player it is ignored.
    fn command(&self, line: &str) {
        let line = line.trim();
        let Some(command) = parse_command(line) else {
            return;
        };
        let sent = (|| -> Result<(), Failure> {
            let Some(session) = self.find_session()? else {
                return Ok(());
            };
            let command = command?;
            let accepted = wait(match command {
                PlayerCommand::Play => session.TryPlayAsync(),
                PlayerCommand::Pause => session.TryPauseAsync(),
                PlayerCommand::Toggle => session.TryTogglePlayPauseAsync(),
                PlayerCommand::Next => session.TrySkipNextAsync(),
                PlayerCommand::Prev => session.TrySkipPreviousAsync(),
                PlayerCommand::Seek(ticks) => session.TryChangePlaybackPositionAsync(ticks),
            })?;
            if !accepted && matches!(command, PlayerCommand::Seek(_)) {
                return Err(Failure("the player refused it".into()));
            }
            Ok(())
        })();
        if let Err(Failure(why)) = sent {
            write_line(io::stderr(), &format!("command {line} failed: {why}"));
        }
    }

    /// Reads the player's state, and its artwork when the track changed. The bool says whether the artwork changed.
    fn read(&mut self) -> Result<(Option<Playing>, bool), Failure> {
        let Some(session) = self.find_session()? else {
            self.watched = None;
            self.track = None;
            self.art = None;
            self.art_offered = false;
            return Ok((None, false));
        };
        if self.watched.as_ref().map(|watched| &watched.session) != Some(&session) {
            // The handlers on the player shown before go first.
            self.watched = None;
            self.watched = Some(Watched::new(&session, &self.notifier)?);
        }

        let properties = wait(session.TryGetMediaPropertiesAsync())?;
        let playback = session.GetPlaybackInfo()?;
        let controls = playback.Controls()?;
        let timeline = session.GetTimelineProperties()?;
        let playing = Playing {
            app: session.SourceAppUserModelId()?.to_string_lossy(),
            title: properties.Title()?.to_string_lossy(),
            artist: properties.Artist()?.to_string_lossy(),
            album: properties.AlbumTitle()?.to_string_lossy(),
            status: playback.PlaybackStatus()?.0,
            can_next: controls.IsNextEnabled()?,
            can_prev: controls.IsPreviousEnabled()?,
            position: timeline.Position()?.duration,
            duration: timeline
                .EndTime()?
                .duration
                .saturating_sub(timeline.StartTime()?.duration),
            updated_at: timeline.LastUpdatedTime()?.unix_millis(),
        };

        // No thumbnail comes through as an error.
        let thumbnail = properties.Thumbnail().ok();
        let key = playing.track_key();
        let mut art_changed = false;
        if self.track.as_deref() != Some(key.as_str()) {
            self.art = thumbnail.as_ref().and_then(read_artwork);
            if self.art.is_none() && thumbnail.is_some() {
                thread::sleep(ART_SECOND_LOOK);
                self.art = thumbnail.as_ref().and_then(read_artwork);
            }
            self.track = Some(key);
            art_changed = true;
            self.art_retry = ArtRetry::after_track_change(Instant::now());
            if thumbnail.is_none() {
                write_line(
                    io::stderr(),
                    &format!("no artwork offered yet for {}", playing.title),
                );
            }
        } else if self
            .art_retry
            .due(self.art.is_some(), thumbnail.is_some(), Instant::now())
        {
            self.art = thumbnail.as_ref().and_then(read_artwork);
            self.art_retry.tried(Instant::now());
            art_changed = self.art.is_some();
        }
        self.art_offered = thumbnail.is_some();
        Ok((Some(playing), art_changed))
    }

    /// Reads the player's state and sends a line when something changed. Err only when stdout is gone.
    fn refresh(&mut self) -> io::Result<()> {
        let (playing, art_changed) = match self.read() {
            Ok(read) => {
                self.last_failure = None;
                read
            }
            Err(Failure(why)) => {
                // The Node helper writes every stderr line to its log, so not again on every look.
                if self.last_failure.as_deref() != Some(why.as_str()) {
                    write_line(io::stderr(), &format!("poll failed: {why}"));
                    self.last_failure = Some(why);
                }
                return Ok(());
            }
        };
        let line = state_line(playing.as_ref(), ArtField::Unchanged);
        if !should_send(self.last_line.as_deref(), &line, art_changed) {
            return Ok(());
        }
        let sent = if art_changed && playing.is_some() {
            let art = self.art.as_deref().map_or(ArtField::None, ArtField::Url);
            try_write_line(io::stdout(), &state_line(playing.as_ref(), art))
        } else {
            try_write_line(io::stdout(), &line)
        };
        self.last_line = Some(line);
        sent
    }

    /// When to look again without being told to: for the safety net, or sooner for another try at the artwork.
    fn next_look(&self, now: Instant) -> Instant {
        let safety_net = now + SAFETY_NET;
        // Not after a failed read: its try would stay due, and the loop would spin.
        if self.last_failure.is_some() {
            return safety_net;
        }
        match self.art_retry.wake_at(self.art.is_some(), self.art_offered) {
            Some(at) => safety_net.min(at.max(now)),
            None => safety_net,
        }
    }
}

/// Hands every line from stdin to the main thread. When stdin closes the process ends, also when the main thread
/// is stuck in a call to a player that doesn't answer.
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

/// Runs the bridge until stdin closes or stdout is gone.
pub fn run(names: &[String]) -> ExitCode {
    let could_not_start = |why: &str| {
        write_line(
            io::stderr(),
            &format!("edge-native: smtc could not start: {why}"),
        );
        ExitCode::from(1)
    };
    let (to_main, messages) = mpsc::channel();
    let mut bridge = match Bridge::start(names, to_main.clone()) {
        Ok(bridge) => bridge,
        Err(Failure(why)) => return could_not_start(&why),
    };
    let reader = thread::Builder::new().name("stdin".into());
    if let Err(error) = reader.spawn(move || read_commands(to_main)) {
        return could_not_start(&error.to_string());
    }

    let mut look_at = Instant::now();
    loop {
        let now = Instant::now();
        if now >= look_at {
            bridge.notifier.waiting.store(false, Ordering::SeqCst);
            if bridge.refresh().is_err() {
                return ExitCode::SUCCESS;
            }
            look_at = bridge.next_look(Instant::now());
            continue;
        }
        match messages.recv_timeout(look_at - now) {
            Ok(Message::Changed) => look_at = look_at.min(Instant::now() + SETTLE),
            Ok(Message::Line(line)) => {
                bridge.command(&line);
                look_at = look_at.min(Instant::now() + AFTER_COMMAND);
            }
            Ok(Message::StdinClosed) | Err(RecvTimeoutError::Disconnected) => {
                return ExitCode::SUCCESS;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

// Nothing here may talk to Windows' media controls or to a player: these tests cover the pure parts, and the
// bounded wait with operations that are made up on the spot.
#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn a_player_matches_when_its_id_contains_a_name() {
        let apple = names(&["AppleMusic", "iTunes", "apple-music-rust"]);
        assert!(app_matches(
            &apple,
            "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App"
        ));
        assert!(app_matches(&apple, "iTunes.exe"));
        assert!(app_matches(&apple, "C:\\Tools\\apple-music-rust.exe"));
        assert!(!app_matches(&apple, "MSEdge"));
        assert!(!app_matches(&apple, "Spotify.exe"));
        assert!(!app_matches(&apple, ""));
        assert!(!app_matches(&[], "MSEdge"));
    }

    #[test]
    fn matching_ignores_case() {
        assert!(app_matches(&names(&["edge"]), "MSEdge"));
        assert!(app_matches(&names(&["EDGE"]), "msedge"));
        assert!(app_matches(
            &names(&["applemusic"]),
            "AppleInc.AppleMusicWin"
        ));
    }

    #[test]
    fn a_name_is_plain_text_not_a_pattern() {
        assert!(!app_matches(&names(&[".*"]), "MSEdge"));
        assert!(!app_matches(&names(&["MS.dge"]), "MSEdge"));
        assert!(app_matches(&names(&["My Player"]), "Some.My Player.exe"));
        assert!(!app_matches(&names(&["My Player"]), "Some.MyPlayer.exe"));
    }

    #[test]
    fn commands() {
        assert_eq!(parse_command("play"), Some(Ok(PlayerCommand::Play)));
        assert_eq!(parse_command("pause"), Some(Ok(PlayerCommand::Pause)));
        assert_eq!(parse_command("toggle"), Some(Ok(PlayerCommand::Toggle)));
        assert_eq!(parse_command("next"), Some(Ok(PlayerCommand::Next)));
        assert_eq!(parse_command("prev"), Some(Ok(PlayerCommand::Prev)));
        assert_eq!(
            parse_command("seek 30.5"),
            Some(Ok(PlayerCommand::Seek(305_000_000)))
        );
    }

    #[test]
    fn a_command_comes_with_its_line_ending_and_in_any_case() {
        assert_eq!(parse_command("toggle\r\n"), Some(Ok(PlayerCommand::Toggle)));
        assert_eq!(parse_command("  next \n"), Some(Ok(PlayerCommand::Next)));
        assert_eq!(parse_command("Pause\n"), Some(Ok(PlayerCommand::Pause)));
        assert_eq!(
            parse_command("seek  12 \n"),
            Some(Ok(PlayerCommand::Seek(120_000_000)))
        );
    }

    #[test]
    fn unknown_lines_are_ignored() {
        for line in [
            "",
            "\n",
            "stop",
            "playing",
            "volume 3",
            "{\"cmd\":\"play\"}",
            "seeker 3",
        ] {
            assert_eq!(parse_command(line), None, "{line:?}");
        }
    }

    #[test]
    fn seek_takes_seconds_with_a_decimal_point() {
        assert_eq!(seek_ticks("0"), Ok(0));
        assert_eq!(seek_ticks("30.5"), Ok(305_000_000));
        assert_eq!(seek_ticks("30.50"), Ok(305_000_000));
        assert_eq!(seek_ticks("187.123456789"), Ok(1_871_234_568));
        assert_eq!(seek_ticks("0.00000004"), Ok(0));
        assert_eq!(seek_ticks("1e-7"), Ok(1));
        assert_eq!(seek_ticks("3600"), Ok(36_000_000_000));
    }

    #[test]
    fn seek_without_a_usable_number_is_a_failed_command() {
        for bad in [
            "", "abc", "30,5", "1 2", "0x10", "nan", "inf", "-inf", "1e300",
        ] {
            let parsed = parse_command(&format!("seek {bad}"));
            assert!(matches!(parsed, Some(Err(_))), "{bad:?}: {parsed:?}");
        }
        assert!(matches!(parse_command("seek"), Some(Err(_))));
    }

    fn playing() -> Playing {
        Playing {
            app: "MSEdge".into(),
            title: "First \"Song\" – naïve".into(),
            artist: "Test Artist".into(),
            album: "Album One".into(),
            status: 4,
            can_next: true,
            can_prev: false,
            position: 305_000_000,
            duration: 1_800_000_000,
            updated_at: 1_798_720_000_123,
        }
    }

    #[test]
    fn the_line_without_a_player() {
        assert_eq!(
            state_line(None, ArtField::Unchanged),
            r#"{"type":"state","active":false}"#
        );
        // There is no artwork without a player, whatever is asked for.
        assert_eq!(
            state_line(None, ArtField::None),
            r#"{"type":"state","active":false}"#
        );
    }

    #[test]
    fn the_line_for_a_player() {
        assert_eq!(
            state_line(Some(&playing()), ArtField::Unchanged),
            concat!(
                r#"{"type":"state","active":true,"app":"MSEdge","title":"First \"Song\" – naïve","#,
                r#""artist":"Test Artist","album":"Album One","status":"Playing","#,
                r#""trackKey":"First \"Song\" – naïve|Test Artist|Album One","#,
                r#""canNext":true,"canPrev":false,"position":30.5,"duration":180,"updatedAt":1798720000123}"#
            )
        );
    }

    #[test]
    fn the_artwork_is_only_on_a_line_that_asks_for_it() {
        let plain = state_line(Some(&playing()), ArtField::Unchanged);
        assert!(!plain.contains("\"art\""));
        let without = state_line(Some(&playing()), ArtField::None);
        assert_eq!(
            without,
            format!("{},\"art\":null}}", plain.trim_end_matches('}'))
        );
        let with = state_line(
            Some(&playing()),
            ArtField::Url("data:image/jpeg;base64,/9j/4A=="),
        );
        assert_eq!(
            with,
            format!(
                "{},\"art\":\"data:image/jpeg;base64,/9j/4A==\"}}",
                plain.trim_end_matches('}')
            )
        );
    }

    #[test]
    fn a_line_is_always_one_line() {
        let mut odd = playing();
        odd.title = "two\nlines\r\nand a \u{2028} separator".into();
        odd.artist = "tab\there".into();
        let line = state_line(Some(&odd), ArtField::None);
        assert!(!line.contains(['\n', '\r', '\u{2028}', '\t']), "{line:?}");
    }

    #[test]
    fn status_names() {
        let names: Vec<String> = (0..=5).map(status_name).collect();
        assert_eq!(
            names,
            ["Closed", "Opened", "Changing", "Stopped", "Playing", "Paused"]
        );
        assert_eq!(status_name(6), "6");
        assert_eq!(status_name(-1), "-1");
    }

    #[test]
    fn the_first_line_always_goes_out() {
        assert!(should_send(
            None,
            r#"{"type":"state","active":false}"#,
            false
        ));
        assert!(should_send(
            None,
            &state_line(Some(&playing()), ArtField::Unchanged),
            false
        ));
    }

    #[test]
    fn the_same_line_does_not_go_out_again() {
        let line = state_line(Some(&playing()), ArtField::Unchanged);
        assert!(!should_send(Some(&line), &line, false));
        let idle = state_line(None, ArtField::Unchanged);
        assert!(!should_send(Some(&idle), &idle, false));
    }

    #[test]
    fn a_line_that_differs_goes_out() {
        let before = state_line(Some(&playing()), ArtField::Unchanged);
        let mut paused = playing();
        paused.status = 5;
        assert!(should_send(
            Some(&before),
            &state_line(Some(&paused), ArtField::Unchanged),
            false
        ));
        let mut moved = playing();
        moved.position += 100_000;
        assert!(should_send(
            Some(&before),
            &state_line(Some(&moved), ArtField::Unchanged),
            false
        ));
        assert!(should_send(
            Some(&before),
            &state_line(None, ArtField::Unchanged),
            false
        ));
        // Less than a hundredth of a second is not a change.
        let mut barely = playing();
        barely.position += 100;
        assert!(!should_send(
            Some(&before),
            &state_line(Some(&barely), ArtField::Unchanged),
            false
        ));
    }

    #[test]
    fn new_artwork_goes_out_even_when_nothing_else_changed() {
        let line = state_line(Some(&playing()), ArtField::Unchanged);
        assert!(should_send(Some(&line), &line, true));
    }

    #[test]
    fn artwork_is_scaled_to_a_square_of_at_most_400() {
        assert_eq!(art_side(3000, 3000), 400);
        assert_eq!(art_side(600, 400), 400);
        assert_eq!(art_side(400, 600), 400);
        assert_eq!(art_side(400, 400), 400);
        assert_eq!(art_side(300, 120), 300);
        assert_eq!(art_side(64, 100), 100);
        assert_eq!(art_side(1, 1), 1);
        assert_eq!(art_side(0, 0), 0);
    }

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn no_artwork_retry_in_the_first_two_seconds_after_a_track_change() {
        let start = Instant::now();
        let retry = ArtRetry::after_track_change(start);
        assert!(!retry.due(false, true, start));
        assert!(!retry.due(false, true, start + Duration::from_millis(1999)));
        assert!(retry.due(false, true, start + 2 * SECOND));
        assert!(retry.due(false, true, start + 60 * SECOND));
        assert_eq!(retry.wake_at(false, true), Some(start + 2 * SECOND));
    }

    #[test]
    fn the_second_artwork_retry_is_two_seconds_after_the_first() {
        let start = Instant::now();
        let mut retry = ArtRetry::after_track_change(start);
        let first = start + 3 * SECOND;
        assert!(retry.due(false, true, first));
        retry.tried(first);
        assert!(!retry.due(false, true, first + Duration::from_millis(1999)));
        assert!(retry.due(false, true, first + 2 * SECOND));
        assert_eq!(retry.wake_at(false, true), Some(first + 2 * SECOND));
    }

    #[test]
    fn there_are_only_two_artwork_retries() {
        let start = Instant::now();
        let mut retry = ArtRetry::after_track_change(start);
        retry.tried(start + 2 * SECOND);
        retry.tried(start + 4 * SECOND);
        assert!(!retry.due(false, true, start + 6 * SECOND));
        assert!(!retry.due(false, true, start + 3600 * SECOND));
        assert_eq!(retry.wake_at(false, true), None);
        // A new track starts over.
        let next = ArtRetry::after_track_change(start + 10 * SECOND);
        assert!(next.due(false, true, start + 12 * SECOND));
    }

    #[test]
    fn no_artwork_retry_with_artwork_or_without_a_thumbnail() {
        let start = Instant::now();
        let retry = ArtRetry::after_track_change(start);
        let later = start + 5 * SECOND;
        assert!(!retry.due(true, true, later));
        assert!(!retry.due(false, false, later));
        assert!(!retry.due(true, false, later));
        // And nothing to wake up for, so a track without artwork costs nothing.
        assert_eq!(retry.wake_at(true, true), None);
        assert_eq!(retry.wake_at(false, false), None);
    }

    #[test]
    fn a_finished_call_hands_over_its_result() {
        let ready = IAsyncOperation::<i32>::ready(Ok(7));
        assert_eq!(wait_for(&ready, Duration::from_secs(5)), Ok(7));
        assert_eq!(wait(Ok(IAsyncOperation::<bool>::ready(Ok(true)))), Ok(true));
        let soon = IAsyncOperation::<i32>::spawn(|| {
            thread::sleep(Duration::from_millis(30));
            Ok(8)
        });
        assert_eq!(wait_for(&soon, Duration::from_secs(5)), Ok(8));
        assert_eq!(
            wait_for_action(&IAsyncAction::ready(Ok(())), Duration::from_secs(5)),
            Ok(())
        );
    }

    #[test]
    fn a_call_that_never_answers_is_given_up_on() {
        let stuck = IAsyncOperation::<i32>::spawn(|| {
            thread::sleep(Duration::from_secs(2));
            Ok(7)
        });
        let started = Instant::now();
        assert_eq!(
            wait_for(&stuck, Duration::from_millis(50)),
            Err(Failure(TIMED_OUT.into()))
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        let stuck = IAsyncAction::spawn(|| {
            thread::sleep(Duration::from_secs(2));
            Ok(())
        });
        assert_eq!(
            wait_for_action(&stuck, Duration::from_millis(50)),
            Err(Failure(TIMED_OUT.into()))
        );
    }

    #[test]
    fn a_failed_call_says_why() {
        let access_denied = windows::core::HRESULT(0x80070005_u32 as i32);
        let failed = IAsyncOperation::<i32>::ready(Err(access_denied.into()));
        let Err(Failure(why)) = wait_for(&failed, Duration::from_secs(5)) else {
            panic!("a failed call must fail");
        };
        assert!(why.ends_with("(0x80070005)"), "{why}");
        assert!(!why.contains(['\r', '\n']), "{why:?}");
        // A call that fails before it starts is a failure too.
        assert!(wait::<i32>(Err(access_denied.into())).is_err());
    }
}
