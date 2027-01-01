// edge-native launcher
// The App launcher's view of Windows, like launcher-edge/helper/launcher.ps1. Started and kept running by
// launcher-edge/helper/bridge.js.
// stdin, one JSON object per line:
//   {"cmd":"apps"}                          -> {"type":"apps","apps":[{id,name,target}]}   (Start menu apps)
//   {"cmd":"watch","ids":[...]}             -> {"type":"running","ids":[...]} now, and whenever the set changes
//   {"cmd":"icon","id":"...","out":"x.png"} -> {"type":"icon","id":"...","ok":true}
//   {"cmd":"launch","id":"..."}             -> brings the app to the front if it's open, otherwise starts it
// stdout: those, and {"type":"log","msg":"..."} for the helper's log. Any other command is ignored; a line that is
// not JSON is logged.
//
// Two threads:
//   main    the thread that calls run(). It makes every call to Windows: the Start menu's objects belong to the
//           thread that made them. After every line, and at least every 1.5 seconds, it looks which apps are open.
//   stdin   hands over the lines, and ends the process when stdin closes, also when the main thread is stuck
//
// Unlike the script:
//   - what ends the script (an "ids" that is missing or is not all strings, a target that is no valid path, the
//     Start menu failing while apps are watched) is passed over, and so is a stdout that nobody reads any more
//   - lines are read as UTF-8, where the script reads them in the console's code page
//   - an app that is started doesn't get hold of the bridge's own pipes
//   - an icon is written under another name first, so a file with its own name is always a whole one
//   - an icon that Windows has none for is logged as well
//   - the JSON has to be JSON: no names without quotes and no single quotes, which PowerShell lets through

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::io::{self, BufRead};
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, HANDLE, HGLOBAL, HWND, LPARAM, SIZE, WAIT_FAILED,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    STREAM_SEEK_END, STREAM_SEEK_SET,
};
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateProcessW, OpenProcess, SetEvent, PROCESS_CREATION_FLAGS,
    PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_LPWSTR};
use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_MENU};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    FolderItem2, IShellDispatch, IShellItemImageFactory, SHCreateItemFromParsingName, Shell,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumWindows, GetWindow, GetWindowLongW, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, MsgWaitForMultipleObjectsEx, PeekMessageW,
    SetForegroundWindow, ShowWindow, GWL_EXSTYLE, GW_OWNER, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE,
    QS_ALLINPUT, SW_RESTORE, WS_EX_TOOLWINDOW,
};

use crate::failure::Failure;
use crate::json::Json;
use crate::process::image_path;
use crate::text::{lower, push_json_string};
use crate::write_line;

/// Without a line from the helper, the open windows are looked at this often.
const LOOK_EVERY: Duration = Duration::from_millis(1500);
/// How long the process may go on after stdin closed, to finish the lines that came before that. Only a call to
/// Windows that hangs takes this long.
const EXIT_GRACE: Duration = Duration::from_secs(5);
/// What the helper's log says first.
const STARTED: &str = "App launcher bridge started";
const ICON_SIZE: i32 = 256;
/// Windows may hand over a larger icon than asked for, but not one like this.
const ICON_MAX_SIDE: i32 = 8192;

/// Parses the arguments after `launcher`: there are none.
pub fn parse_args<I: Iterator<Item = String>>(mut args: I) -> Result<(), String> {
    match args.next() {
        None => Ok(()),
        Some(extra) => Err(format!("unexpected argument \"{extra}\" after launcher")),
    }
}

// ---------- the lines from the helper ----------

#[derive(Debug, PartialEq)]
enum Command {
    /// Tell about all Start menu apps.
    Apps,
    /// The apps to report on from now on.
    Watch(Vec<String>),
    /// Save an app's icon. Without an id or a file it can't be done, which the answer says.
    Icon {
        id: Option<String>,
        out: Option<String>,
    },
    Launch(String),
}

/// A line from stdin. None for one that is to be ignored, Err for one that is to be logged.
fn parse_command(line: &str) -> Result<Option<Command>, String> {
    if line.trim().is_empty() {
        return Ok(None);
    }
    let line = Json::parse(line)?;
    let text = |name: &str| line.get(name).and_then(Json::text).map(str::to_string);
    let Some(cmd) = text("cmd") else {
        return Ok(None);
    };
    Ok(Some(match cmd.to_ascii_lowercase().as_str() {
        "apps" => Command::Apps,
        "watch" => Command::Watch(match line.get("ids") {
            Some(Json::List(ids)) => ids
                .iter()
                .filter_map(Json::text)
                .map(str::to_string)
                .collect(),
            Some(Json::Text(id)) => vec![id.clone()],
            _ => Vec::new(),
        }),
        "icon" => Command::Icon {
            id: text("id"),
            out: text("out"),
        },
        "launch" => Command::Launch(text("id").ok_or("launch without an id")?),
        _ => return Ok(None),
    }))
}

// ---------- the lines to the helper ----------

fn log_line(message: &str) -> String {
    let mut line = String::from(r#"{"type":"log","msg":"#);
    push_json_string(&mut line, message);
    line.push('}');
    line
}

fn apps_line(apps: &[App]) -> String {
    let mut line = String::from(r#"{"type":"apps","apps":["#);
    for (at, app) in apps.iter().enumerate() {
        line.push_str(if at == 0 { "{\"id\":" } else { ",{\"id\":" });
        push_json_string(&mut line, &app.id);
        line.push_str(",\"name\":");
        push_json_string(&mut line, &app.name);
        line.push_str(",\"target\":");
        push_json_string(&mut line, &app.target);
        line.push('}');
    }
    line.push_str("]}");
    line
}

fn running_line(ids: &[String]) -> String {
    let mut line = String::from(r#"{"type":"running","ids":["#);
    for (at, id) in ids.iter().enumerate() {
        if at > 0 {
            line.push(',');
        }
        push_json_string(&mut line, id);
    }
    line.push_str("]}");
    line
}

fn icon_line(id: Option<&str>, ok: bool) -> String {
    let mut line = String::from(r#"{"type":"icon","id":"#);
    match id {
        Some(id) => push_json_string(&mut line, id),
        None => line.push_str("null"),
    }
    line.push_str(&format!(",\"ok\":{ok}}}"));
    line
}

// ---------- which window is an app's ----------

/// A Start menu app, as Windows lists it.
#[derive(Debug, PartialEq, Clone)]
struct App {
    /// Its app ID (AUMID), or a path or web address for what has none.
    id: String,
    name: String,
    /// The file its shortcut points to, or nothing.
    target: String,
}

/// An open window of the kind that has a button on the taskbar.
#[derive(Debug, PartialEq, Clone)]
struct Window {
    handle: isize,
    /// The window's own app ID or else its process's, in lower case. Empty when neither has one.
    aumid: String,
    /// The path of its process's exe, in lower case. Empty when Windows won't tell.
    exe: String,
}

impl Window {
    fn new(handle: isize, aumid: &str, exe: &str) -> Self {
        Self {
            handle,
            aumid: lowercase(aumid),
            exe: lowercase(exe),
        }
    }
}

/// Upper and lower case count as the same wherever two of these texts are compared.
fn lowercase(text: &str) -> String {
    text.chars().map(lower).collect()
}

/// What an app's windows are told by. All of it in lower case.
#[derive(Debug, PartialEq, Clone)]
struct Marks {
    id: String,
    /// The app's exe, when its target is a path on a drive.
    exe: Option<String>,
    /// The start of the path of everything in the exe's folder and below it, unless that folder is a broad one.
    below: Option<String>,
}

impl Marks {
    fn new(app: &App, broad: &[String]) -> Self {
        let exe = Some(lowercase(&app.target)).filter(|target| is_on_a_drive(target));
        let below = exe
            .as_deref()
            .and_then(folder_of)
            .filter(|folder| !broad.contains(folder))
            .map(|folder| folder + "\\");
        Self {
            id: lowercase(&app.id),
            exe,
            below,
        }
    }

    /// The window to bring to the front for this app: one with its app ID, else one of its exe, else one of any exe
    /// in or below its folder. Of several, the first.
    fn find<'a>(&self, windows: &'a [Window]) -> Option<&'a Window> {
        let first = |is_it: &dyn Fn(&Window) -> bool| windows.iter().find(|window| is_it(window));
        first(&|window| !window.aumid.is_empty() && window.aumid == self.id)
            .or_else(|| {
                let exe = self.exe.as_ref()?;
                first(&|window| window.exe == *exe)
            })
            .or_else(|| {
                let below = self.below.as_ref()?;
                first(&|window| window.exe.starts_with(below))
            })
    }
}

/// Whether a target (in lower case) starts with a drive, as in c:\. Others start with a known folder's GUID, or are
/// a web address.
fn is_on_a_drive(target: &str) -> bool {
    matches!(target.as_bytes(), [b'a'..=b'z', b':', b'\\', ..])
}

/// The folder a file on a drive is in, without a "\" at its end, the way the script gets it (.NET's
/// Path.GetDirectoryName): "/" counts as "\", and several of them as one. None for a file right on the drive, which
/// tells no app from another, and for what can't be a path.
fn folder_of(file: &str) -> Option<String> {
    if file
        .chars()
        .any(|c| c < ' ' || matches!(c, '"' | '<' | '>' | '|'))
    {
        return None;
    }
    let mut path = String::with_capacity(file.len());
    for c in file.chars() {
        let c = if c == '/' { '\\' } else { c };
        if c != '\\' || !path.ends_with('\\') {
            path.push(c);
        }
    }
    let (folder, _) = path.rsplit_once('\\')?;
    folder.contains('\\').then(|| folder.to_string())
}

/// The folders that say nothing about an app, in lower case: many apps have their exe right in one of these, so
/// another exe from there is not the same app. `variable` reads an environment variable.
fn broad_folders(variable: impl Fn(&str) -> Option<String>) -> Vec<String> {
    [
        ("windir", ""),
        ("windir", "\\System32"),
        ("windir", "\\SysWOW64"),
        ("ProgramFiles", ""),
        ("ProgramFiles(x86)", ""),
        ("LOCALAPPDATA", ""),
        ("LOCALAPPDATA", "\\Programs"),
        ("LOCALAPPDATA", "\\Microsoft\\WindowsApps"),
        ("APPDATA", ""),
    ]
    .iter()
    .map(|(name, below)| variable(name).unwrap_or_default() + below)
    .map(|folder| lowercase(folder.trim_end_matches('\\')))
    .filter(|folder| !folder.is_empty())
    .collect()
}

// ---------- icons ----------

/// A picture of 4 bytes to a pixel: blue, green, red, alpha, the top row first.
#[derive(Debug, PartialEq, Clone)]
struct Image {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// Makes what Windows hands over for an icon into what goes in the PNG. `pixels` is an Image's.
/// - The colours come multiplied by the alpha, and a PNG has them as they are.
/// - An icon without any alpha is an old one, without transparency: it is all opaque.
/// - A dark glyph without colour is one meant for a light taskbar. It becomes a white one, for the dark tiles.
fn finish_icon(pixels: &mut [u8]) {
    let pixels = pixels.as_chunks_mut::<4>().0;
    let has_alpha = pixels.iter().any(|pixel| pixel[3] != 0);
    for [colours @ .., alpha] in pixels.iter_mut() {
        if !has_alpha {
            *alpha = 255;
        } else if (1..255).contains(alpha) {
            for colour in colours {
                // Never above 255 with the min.
                *colour = (u32::from(*colour) * 255 / u32::from(*alpha)).min(255) as u8;
            }
        }
    }
    if is_dark_glyph(pixels) {
        for [colours @ .., _] in pixels {
            for colour in colours {
                *colour = 255 - *colour;
            }
        }
    }
}

/// Whether what can be seen of an icon is dark and has next to no colour.
fn is_dark_glyph(pixels: &[[u8; 4]]) -> bool {
    let (mut seen, mut brightness, mut colour) = (0u32, 0f64, 0f64);
    for &[blue, green, red, alpha] in pixels {
        if alpha < 128 {
            continue;
        }
        let most = red.max(green).max(blue);
        let least = red.min(green).min(blue);
        brightness +=
            0.2126 * f64::from(red) + 0.7152 * f64::from(green) + 0.0722 * f64::from(blue);
        colour += f64::from(most - least);
        seen += 1;
    }
    let seen = f64::from(seen);
    seen > 0.0 && brightness / seen < 60.0 && colour / seen < 30.0
}

// ---------- what the bridge does ----------

/// All that the bridge does to the PC and reads from it. The real one is WindowsPc; the tests have their own.
/// A window is the number Windows knows it by (its HWND).
trait Pc {
    /// The Start menu's apps, in Windows' order.
    fn apps(&mut self) -> Result<Vec<App>, Failure>;

    /// Every window there is, the one in front first.
    fn windows(&mut self) -> Vec<isize>;
    fn is_visible(&mut self, window: isize) -> bool;
    /// Whether it belongs to another window, as a dialog does.
    fn has_owner(&mut self, window: isize) -> bool;
    fn extended_style(&mut self, window: isize) -> u32;
    fn title_length(&mut self, window: isize) -> i32;
    /// Why Windows shows nothing of a window that counts as visible. 0 when it does show it, None when it won't tell.
    fn cloaked(&mut self, window: isize) -> Option<u32>;
    fn process_id(&mut self, window: isize) -> u32;
    /// The app ID that a window has of its own. Empty for most.
    fn window_aumid(&mut self, window: isize) -> String;
    /// A process's exe and its app ID. Empty for what Windows won't tell.
    fn process_marks(&mut self, pid: u32) -> (String, String);

    /// Brings a window to the front.
    fn focus(&mut self, window: isize);
    /// Starts a program with this command line, which begins with Explorer.
    fn start(&mut self, command: &str) -> Result<(), Failure>;
    /// An app's icon as Windows has it.
    fn icon(&mut self, id: &str) -> Result<Image, Failure>;
    /// Saves a picture as a PNG.
    fn save(&mut self, image: &Image, out: &str) -> Result<(), Failure>;
    /// Writes a line to stdout.
    fn say(&mut self, line: &str);
}

/// Whether a window is one that the user would call open: seen, with a title, and not a part of another one.
fn is_an_apps_window(pc: &mut impl Pc, window: isize) -> bool {
    pc.is_visible(window)
        && !pc.has_owner(window)
        && pc.extended_style(window) & WS_EX_TOOLWINDOW.0 == 0
        && pc.title_length(window) != 0
        // Windows keeps the window of a Store app that was closed, and of one on another desktop, and doesn't show it.
        && matches!(pc.cloaked(window), None | Some(0))
}

/// The windows that can be an app's, the one in front first.
fn open_windows(pc: &mut impl Pc) -> Vec<Window> {
    // One process can have many windows, and is asked once.
    let mut processes: HashMap<u32, (String, String)> = HashMap::new();
    let mut open = Vec::new();
    for window in pc.windows() {
        if !is_an_apps_window(pc, window) {
            continue;
        }
        let pid = pc.process_id(window);
        let (exe, process_aumid) = processes
            .entry(pid)
            .or_insert_with(|| pc.process_marks(pid));
        let own = pc.window_aumid(window);
        let aumid = if own.is_empty() { process_aumid } else { &own };
        open.push(Window::new(window, aumid, exe));
    }
    open
}

/// Saves an app's icon the way the tiles want it.
fn save_icon(pc: &mut impl Pc, id: &str, out: &str) -> Result<(), Failure> {
    let mut image = pc.icon(id)?;
    finish_icon(&mut image.pixels);
    pc.save(&image, out)
}

/// The command line that starts an app. An id with spaces has no quotes around it: Explorer takes all that follows
/// its own name.
fn start_command(id: &str) -> String {
    format!("\"explorer.exe\" shell:AppsFolder\\{id}")
}

/// All that the bridge knows from one line to the next.
struct Launcher {
    broad: Vec<String>,
    /// The Start menu's apps by their id in lower case. Read when they are first needed, and again on "apps".
    apps: HashMap<String, (App, Marks)>,
    watched: Vec<String>,
    /// The ids that the last "running" line had. None when the next look has to send one whatever it finds.
    last_running: Option<Vec<String>>,
    /// The Start menu could not be read for the watched apps, and the log has it.
    told_no_apps: bool,
}

impl Launcher {
    fn new(broad: Vec<String>) -> Self {
        Self {
            broad,
            apps: HashMap::new(),
            watched: Vec::new(),
            last_running: None,
            told_no_apps: false,
        }
    }

    /// Reads the Start menu. What was known before stays when that fails.
    fn load_apps(&mut self, pc: &mut impl Pc) -> Result<Vec<App>, Failure> {
        let list = pc.apps()?;
        self.apps = list
            .iter()
            .map(|app| {
                let marks = Marks::new(app, &self.broad);
                (marks.id.clone(), (app.clone(), marks))
            })
            .collect();
        self.told_no_apps = false;
        Ok(list)
    }

    /// Does what a line from stdin asks.
    fn line(&mut self, pc: &mut impl Pc, line: &str) {
        let done = match parse_command(line) {
            Ok(Some(command)) => self.command(pc, command),
            Ok(None) => Ok(()),
            Err(why) => Err(Failure(why)),
        };
        if let Err(Failure(why)) = done {
            pc.say(&log_line(&format!("error: {why}")));
        }
    }

    fn command(&mut self, pc: &mut impl Pc, command: Command) -> Result<(), Failure> {
        match command {
            Command::Apps => {
                let list = self.load_apps(pc)?;
                pc.say(&apps_line(&list));
            }
            Command::Watch(ids) => {
                self.watched = ids;
                self.last_running = None;
            }
            Command::Icon { id, out } => {
                let saved = match (&id, &out) {
                    (Some(id), Some(out)) => save_icon(pc, id, out),
                    _ => Err(Failure("it needs an id and a file".into())),
                };
                if let Err(Failure(why)) = &saved {
                    let id = id.as_deref().unwrap_or("");
                    pc.say(&log_line(&format!("icon failed for {id}: {why}")));
                }
                pc.say(&icon_line(id.as_deref(), saved.is_ok()));
            }
            Command::Launch(id) => {
                if self.apps.is_empty() {
                    self.load_apps(pc)?;
                }
                let Some((app, marks)) = self.apps.get(&lowercase(&id)) else {
                    pc.say(&log_line(&format!("not a Start menu app: {id}")));
                    return Ok(());
                };
                let done = match marks.find(&open_windows(pc)) {
                    Some(window) => {
                        pc.focus(window.handle);
                        "focused"
                    }
                    None => {
                        pc.start(&start_command(&app.id))?;
                        "launched"
                    }
                };
                pc.say(&log_line(&format!("{done} {}", app.name)));
                self.last_running = None;
            }
        }
        Ok(())
    }

    /// Looks which of the watched apps are open, and tells when that changed.
    fn look(&mut self, pc: &mut impl Pc) {
        if self.watched.is_empty() {
            return;
        }
        if self.apps.is_empty() {
            if let Err(Failure(why)) = self.load_apps(pc) {
                // It is tried again with every look, and said once.
                if !self.told_no_apps {
                    self.told_no_apps = true;
                    pc.say(&log_line(&format!("error: {why}")));
                }
            }
        }
        let windows = open_windows(pc);
        let is_open = |id: &&String| {
            self.apps
                .get(&lowercase(id))
                .is_some_and(|(_, marks)| marks.find(&windows).is_some())
        };
        let running: Vec<String> = self.watched.iter().filter(is_open).cloned().collect();
        if self.last_running.as_ref() != Some(&running) {
            pc.say(&running_line(&running));
            self.last_running = Some(running);
        }
    }
}

// ---------- Windows ----------

struct WindowsPc;

/// A bitmap that is deleted when it goes.
struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: it is ours, it is not selected anywhere, and nobody has it after this.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

impl Bitmap {
    fn image(&self) -> Result<Image, Failure> {
        let mut about = BITMAP::default();
        let size = std::mem::size_of::<BITMAP>() as i32;
        // SAFETY: the BITMAP is ours to be written to, and `size` is its size.
        let told = unsafe { GetObjectW(self.0.into(), size, Some((&raw mut about).cast())) };
        let (width, height) = (about.bmWidth, about.bmHeight);
        let sides = 1..=ICON_MAX_SIDE;
        if told == 0 || !sides.contains(&width) || !sides.contains(&height) {
            return Err(Failure(format!("Windows' image is {width} x {height}")));
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: the top row first.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        // SAFETY: the buffer has room for `height` rows of `width` pixels of 4 bytes, which is what the header asks
        // for, and a 32-bit image writes no colour table after the header. The DC is deleted again.
        let rows = unsafe {
            let dc = CreateCompatibleDC(None);
            let rows = GetDIBits(
                dc,
                self.0,
                0,
                height as u32,
                Some(pixels.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            );
            let _ = DeleteDC(dc);
            rows
        };
        if rows != height {
            return Err(Failure(format!(
                "Windows gave {rows} of the image's {height} rows"
            )));
        }
        Ok(Image {
            width: width as u32,
            height: height as u32,
            pixels,
        })
    }
}

fn app_icon(id: &str) -> Result<Bitmap, Failure> {
    let path = HSTRING::from(format!("shell:AppsFolder\\{id}"));
    let size = SIZE {
        cx: ICON_SIZE,
        cy: ICON_SIZE,
    };
    // SAFETY: plain calls. The bitmap is handed over to us.
    let bitmap = unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None)?;
        item.GetImage(size, SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY)?
    };
    if bitmap.is_invalid() {
        return Err(Failure("Windows has no image for it".into()));
    }
    Ok(Bitmap(bitmap))
}

fn png(image: &Image) -> Result<Vec<u8>, Failure> {
    let (width, height) = (image.width, image.height);
    // SAFETY: plain calls, in the order the encoder wants them. The stream is read into a buffer that has room for
    // as much as the call is told.
    unsafe {
        let imaging: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = imaging.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(|| Failure("Windows' PNG encoder has no frame".into()))?;
        frame.Initialize(None)?;
        frame.SetSize(width, height)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        if format != GUID_WICPixelFormat32bppBGRA {
            return Err(Failure(
                "Windows' PNG encoder won't take these pixels".into(),
            ));
        }
        frame.WritePixels(height, width * 4, &image.pixels)?;
        frame.Commit()?;
        encoder.Commit()?;

        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let size = u32::try_from(size).map_err(|_| "the PNG is too large".to_string())?;
        let mut png = vec![0u8; size as usize];
        let mut read = 0;
        stream
            .Read(png.as_mut_ptr().cast(), size, Some(&mut read))
            .ok()?;
        png.truncate(read as usize);
        Ok(png)
    }
}

/// Writes a file, and its folder if need be. The helper takes a file with this name for a finished icon and never
/// asks for it again, so what is written only gets the name when all of it is there.
fn write_whole(out: &str, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = Path::new(out).parent() {
        fs::create_dir_all(folder)?;
    }
    let unfinished = format!("{out}.part");
    let written = fs::write(&unfinished, bytes).and_then(|()| fs::rename(&unfinished, out));
    if written.is_err() {
        let _ = fs::remove_file(&unfinished);
    }
    written
}

/// Windows calls this for every window. `windows` is the list that EnumWindows was given.
unsafe extern "system" fn window_listed(window: HWND, windows: LPARAM) -> BOOL {
    // SAFETY: it points to the Vec in WindowsPc::windows, which waits for the last of these calls.
    unsafe { &mut *(windows.0 as *mut Vec<isize>) }.push(window.0 as isize);
    true.into()
}

fn hwnd(window: isize) -> HWND {
    HWND(window as *mut c_void)
}

// Windows refuses a window that is gone with every one of these calls.
impl Pc for WindowsPc {
    fn apps(&mut self) -> Result<Vec<App>, Failure> {
        // SAFETY: plain calls, on the one thread that uses these objects. Only a VARIANT that says it holds a string
        // is read as one.
        unsafe {
            let shell: IShellDispatch = CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER)?;
            let items = shell
                .NameSpace(&VARIANT::from("shell:AppsFolder"))?
                .Items()?;
            let target_property = "System.Link.TargetParsingPath".into();
            let mut apps = Vec::new();
            for index in 0..items.Count()? {
                // One that was just uninstalled can't be asked any more.
                let Ok(item) = items.Item(&VARIANT::from(index)) else {
                    continue;
                };
                let id = String::from_utf16_lossy(&item.Path().unwrap_or_default());
                if id.is_empty() {
                    continue;
                }
                let target = item
                    .cast::<FolderItem2>()
                    .and_then(|item| item.ExtendedProperty(&target_property))
                    .ok()
                    .filter(|target| target.vt() == VT_BSTR)
                    .map(|target| {
                        String::from_utf16_lossy(&target.Anonymous.Anonymous.Anonymous.bstrVal)
                    });
                apps.push(App {
                    id,
                    name: String::from_utf16_lossy(&item.Name().unwrap_or_default()),
                    target: target.unwrap_or_default(),
                });
            }
            Ok(apps)
        }
    }

    fn windows(&mut self) -> Vec<isize> {
        let mut windows: Vec<isize> = Vec::new();
        // SAFETY: the calls back are made before this returns, so the list outlives them, and nothing else uses it in
        // the meantime. A list that Windows cuts short is used as it is.
        let _ = unsafe { EnumWindows(Some(window_listed), LPARAM(&raw mut windows as isize)) };
        windows
    }

    fn is_visible(&mut self, window: isize) -> bool {
        // SAFETY: a plain call.
        unsafe { IsWindowVisible(hwnd(window)) }.as_bool()
    }

    fn has_owner(&mut self, window: isize) -> bool {
        // SAFETY: a plain call.
        unsafe { GetWindow(hwnd(window), GW_OWNER) }.is_ok()
    }

    fn extended_style(&mut self, window: isize) -> u32 {
        // SAFETY: a plain call.
        unsafe { GetWindowLongW(hwnd(window), GWL_EXSTYLE) as u32 }
    }

    fn title_length(&mut self, window: isize) -> i32 {
        // SAFETY: a plain call.
        unsafe { GetWindowTextLengthW(hwnd(window)) }
    }

    fn cloaked(&mut self, window: isize) -> Option<u32> {
        let mut cloaked = 0u32;
        // SAFETY: the attribute is as large as the call is told.
        unsafe { DwmGetWindowAttribute(hwnd(window), DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4) }
            .ok()
            .map(|()| cloaked)
    }

    fn process_id(&mut self, window: isize) -> u32 {
        let mut pid = 0;
        // SAFETY: a plain call; the number is ours to be written to.
        unsafe { GetWindowThreadProcessId(hwnd(window), Some(&mut pid)) };
        pid
    }

    fn window_aumid(&mut self, window: isize) -> String {
        // SAFETY: plain calls. The string is the PROPVARIANT's, which is still there when it is read, and only a
        // PROPVARIANT that says it holds a string is read as one.
        unsafe {
            let store = SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd(window));
            let Ok(value) = store.and_then(|store| store.GetValue(&PKEY_AppUserModel_ID)) else {
                return String::new();
            };
            let value = &value.Anonymous.Anonymous;
            if value.vt != VT_LPWSTR || value.Anonymous.pwszVal.is_null() {
                return String::new();
            }
            String::from_utf16_lossy(value.Anonymous.pwszVal.as_wide())
        }
    }

    fn process_marks(&mut self, pid: u32) -> (String, String) {
        // SAFETY: the handle is closed again, and the buffer is as long as the call is told.
        unsafe {
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return Default::default();
            };
            let exe = image_path(process).unwrap_or_default();
            let mut aumid = [0u16; 512];
            let mut len = aumid.len() as u32;
            let told =
                GetApplicationUserModelId(process, &mut len, Some(PWSTR(aumid.as_mut_ptr())));
            let _ = CloseHandle(process);
            let aumid = if told == ERROR_SUCCESS {
                let end = aumid.iter().position(|&unit| unit == 0);
                String::from_utf16_lossy(&aumid[..end.unwrap_or(aumid.len())])
            } else {
                String::new()
            };
            (exe, aumid)
        }
    }

    fn focus(&mut self, window: isize) {
        let window = hwnd(window);
        // SAFETY: plain calls, which refuse a window that is gone.
        unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            // Windows only lets a program that just had input bring a window to the front. A tap on Alt counts.
            let alt = VK_MENU.0 as u8;
            keybd_event(alt, 0, Default::default(), 0);
            keybd_event(alt, 0, KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(window);
        }
    }

    fn start(&mut self, command: &str) -> Result<(), Failure> {
        // Explorer's own path, so that no other explorer.exe is found first.
        let mut folder = [0u16; 260];
        // SAFETY: the buffer is as long as the call is told.
        let len = unsafe { GetWindowsDirectoryW(Some(&mut folder)) } as usize;
        let folder = folder.get(..len).filter(|folder| !folder.is_empty());
        let folder = folder.ok_or_else(|| Failure("where Windows is can't be told".into()))?;
        let explorer = HSTRING::from(format!(
            "{}\\explorer.exe",
            String::from_utf16_lossy(folder)
        ));
        let mut command: Vec<u16> = command.encode_utf16().chain([0]).collect();
        let startup = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut started = PROCESS_INFORMATION::default();
        // SAFETY: both strings end with a 0 and are there for as long as the call lasts, and the command is ours to be
        // written to, as the call wants. No handle is handed on, and the two it returns are closed.
        unsafe {
            CreateProcessW(
                &explorer,
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                PROCESS_CREATION_FLAGS(0),
                None,
                PCWSTR::null(),
                &startup,
                &mut started,
            )?;
            let _ = CloseHandle(started.hThread);
            let _ = CloseHandle(started.hProcess);
        }
        Ok(())
    }

    fn icon(&mut self, id: &str) -> Result<Image, Failure> {
        app_icon(id)?.image()
    }

    fn save(&mut self, image: &Image, out: &str) -> Result<(), Failure> {
        write_whole(out, &png(image)?).map_err(|error| Failure(error.to_string()))
    }

    fn say(&mut self, line: &str) {
        write_line(io::stdout(), line);
    }
}

// ---------- running it ----------

enum Message {
    /// A line from stdin.
    Line(String),
    /// stdin is closed: the helper is gone or wants the bridge to stop.
    StdinClosed,
}

/// Hands every line from stdin to the main thread, and sets `arrived` for each. When stdin closes the process ends,
/// also when the main thread is stuck in a call to Windows.
fn read_lines(to_main: Sender<Message>, arrived: isize) {
    let send = |message| {
        let sent = to_main.send(message).is_ok();
        // SAFETY: the event is never closed.
        let _ = unsafe { SetEvent(HANDLE(arrived as *mut c_void)) };
        sent
    };
    let mut stdin = io::stdin().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        match stdin.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if !send(Message::Line(String::from_utf8_lossy(&line).into_owned())) {
                    return;
                }
            }
        }
    }
    send(Message::StdinClosed);
    thread::sleep(EXIT_GRACE);
    std::process::exit(0);
}

/// Waits for the next message from the stdin thread. None when there was none for LOOK_EVERY.
/// Windows gives a thread with Start menu objects a hidden window, and programs that tell every window something wait
/// for this one's answer too. So it is answered in the meantime.
fn next_message(messages: &Receiver<Message>, arrived: HANDLE) -> Option<Message> {
    let until = Instant::now() + LOOK_EVERY;
    loop {
        // SAFETY: plain calls; the MSG is ours to be written to.
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        match messages.try_recv() {
            Ok(message) => return Some(message),
            Err(TryRecvError::Disconnected) => return Some(Message::StdinClosed),
            Err(TryRecvError::Empty) => {}
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        // Rounded up, so that the last millisecond is not spent going round and round.
        let ms = left.as_millis() as u32 + 1;
        // SAFETY: a plain call; the event is never closed.
        let woken = unsafe {
            MsgWaitForMultipleObjectsEx(Some(&[arrived]), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if woken == WAIT_FAILED {
            thread::sleep(left.min(Duration::from_millis(100)));
        }
    }
}

/// Runs the bridge until stdin closes.
pub fn run() -> ExitCode {
    let could_not_start = |why: &str| {
        write_line(
            io::stderr(),
            &format!("edge-native: launcher could not start: {why}"),
        );
        ExitCode::from(1)
    };
    // SAFETY: a plain call, before any other use of COM on this thread. It is never undone: the thread is the process's.
    if let Err(error) = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok() {
        return could_not_start(&Failure::from(error).0);
    }
    // SAFETY: a plain call. The event is there for as long as the process is.
    let arrived = match unsafe { CreateEventW(None, false, false, PCWSTR::null()) } {
        Ok(event) => event,
        Err(error) => return could_not_start(&Failure::from(error).0),
    };
    let (to_main, messages) = mpsc::channel();
    let event = arrived.0 as isize;
    let reader = thread::Builder::new().name("stdin".into());
    if let Err(error) = reader.spawn(move || read_lines(to_main, event)) {
        return could_not_start(&error.to_string());
    }

    let mut pc = WindowsPc;
    let mut launcher = Launcher::new(broad_folders(|name| {
        std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
    }));
    pc.say(&log_line(STARTED));
    loop {
        match next_message(&messages, arrived) {
            Some(Message::Line(line)) => launcher.line(&mut pc, &line),
            Some(Message::StdinClosed) => return ExitCode::SUCCESS,
            None => {}
        }
        launcher.look(&mut pc);
    }
}

// ---------- tests ----------
// No test looks at a window, opens an app or writes an icon: the PC is made up. testdata/launcher-golden.txt is what
// the script itself found, drew, said and did on the same made-up PC: tools/launcher-golden.ps1 runs the script's own
// code to write it.

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const GOLDEN: &str = include_str!("../testdata/launcher-golden.txt");

    fn bytes(hex: &str) -> Vec<u8> {
        hex.as_bytes()
            .chunks(2)
            .map(|two| u8::from_str_radix(std::str::from_utf8(two).unwrap(), 16).unwrap())
            .collect()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn app(id: &str, target: &str) -> App {
        App {
            id: id.into(),
            name: "x".into(),
            target: target.into(),
        }
    }

    /// The golden file's lines, each in its parts.
    fn golden() -> impl Iterator<Item = Vec<&'static str>> {
        GOLDEN
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| line.split('\t').collect())
    }

    // ---------- the script's own answers ----------

    #[test]
    fn the_same_window_is_found_as_by_the_script() {
        let mut places: HashMap<&str, &str> = HashMap::new();
        let (mut broad, mut theirs) = (Vec::new(), Vec::new());
        let mut windows = Vec::new();
        let (mut finds, mut hits, mut lists) = (0, 0, 0);
        for part in golden() {
            match part[..] {
                ["places"] => {
                    places.clear();
                    theirs.clear();
                }
                ["place", name, folder] => {
                    places.insert(name, folder);
                    broad = broad_folders(|name| places.get(name).map(|folder| folder.to_string()));
                }
                ["broad", folder] => {
                    theirs.push(folder);
                    if theirs.len() == broad.len() {
                        assert_eq!(broad, theirs);
                        lists += 1;
                    }
                }
                ["desk"] => windows.clear(),
                ["win", handle, aumid, exe] => {
                    windows.push(Window::new(handle.parse().unwrap(), aumid, exe));
                }
                ["find", id, target, found] => {
                    let window = Marks::new(&app(id, target), &broad).find(&windows);
                    let ours = window.map_or("-".to_string(), |window| window.handle.to_string());
                    assert_eq!(ours, found, "{id:?} {target:?} among {windows:?}");
                    finds += 1;
                    hits += usize::from(found != "-");
                }
                _ => {}
            }
        }
        assert_eq!(lists, 2);
        assert!(finds > 400 && hits > 150, "{finds} {hits}");
    }

    #[test]
    fn an_icon_becomes_the_same_picture_as_with_the_script() {
        let (mut icons, mut flipped, mut tables) = (0, 0, 0);
        for part in golden() {
            match part[..] {
                ["icon", width, height, from, to] => {
                    let mut pixels = bytes(from);
                    let size: usize =
                        width.parse::<usize>().unwrap() * height.parse::<usize>().unwrap();
                    assert_eq!(pixels.len(), size * 4);
                    finish_icon(&mut pixels);
                    assert_eq!(hex(&pixels), to, "{width}x{height} {from}");
                    icons += 1;
                    flipped += usize::from(to.starts_with("fff"));
                }
                ["every", hash] => {
                    let mut pixels: Vec<u8> = (0..65536u32)
                        .flat_map(|i| {
                            [
                                i as u8,
                                255 - i as u8,
                                (i as u8).wrapping_mul(7),
                                (i >> 8) as u8,
                            ]
                        })
                        .collect();
                    finish_icon(&mut pixels);
                    let ours = pixels.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
                    });
                    assert_eq!(format!("{ours:016x}"), hash);
                    tables += 1;
                }
                _ => {}
            }
        }
        assert_eq!(tables, 1);
        assert!(icons > 100 && flipped > 3, "{icons} {flipped}");
    }

    struct FakeWindow {
        handle: isize,
        visible: bool,
        owner: bool,
        style: u32,
        title: i32,
        cloaked: Option<u32>,
        minimised: bool,
        pid: u32,
        aumid: String,
    }

    /// The made-up PC: tools/launcher-golden.ps1, class Fake.
    #[derive(Default)]
    struct FakePc {
        menu: Vec<App>,
        /// Reading the Start menu fails.
        no_menu: bool,
        windows: Vec<FakeWindow>,
        processes: HashMap<u32, (String, String)>,
        /// How often a process was asked about.
        asked: usize,
        icons: HashMap<String, Result<Image, String>>,
        /// Starting and saving fail.
        refuses: bool,
        /// What was said and done, in the golden file's words.
        did: Vec<String>,
    }

    impl FakePc {
        /// A line of the golden file about the PC. False when it is about something else.
        fn becomes(&mut self, part: &[&str]) -> bool {
            match *part {
                ["apps"] => self.menu.clear(),
                // One without an id is left out by WindowsPc.
                ["app", "", ..] => {}
                ["app", id, name, target] => self.menu.push(App {
                    id: id.into(),
                    name: name.into(),
                    target: target.trim_start_matches('!').into(),
                }),
                ["windows"] => self.windows.clear(),
                ["window", handle, visible, owner, style, title, cloaked, minimised, pid, aumid] => {
                    self.windows.push(FakeWindow {
                        handle: handle.parse().unwrap(),
                        visible: visible == "1",
                        owner: owner != "0",
                        style: u32::from_str_radix(style, 16).unwrap(),
                        title: title.parse().unwrap(),
                        cloaked: cloaked.parse().ok(),
                        minimised: minimised == "1",
                        pid: pid.parse().unwrap(),
                        aumid: aumid.trim_start_matches('-').into(),
                    });
                }
                ["process", pid, exe, aumid] => {
                    self.processes
                        .insert(pid.parse().unwrap(), (exe.into(), aumid.into()));
                }
                ["image", id, error, width, height, pixels] => {
                    let image = Image {
                        width: width.parse().unwrap(),
                        height: height.parse().unwrap(),
                        pixels: bytes(pixels),
                    };
                    let image = if error == "0" {
                        Ok(image)
                    } else {
                        Err(error.into())
                    };
                    self.icons.insert(id.into(), image);
                }
                _ => return false,
            }
            true
        }

        fn window(&mut self, handle: isize) -> &mut FakeWindow {
            let found = self
                .windows
                .iter_mut()
                .find(|window| window.handle == handle);
            found.unwrap()
        }

        fn taken(&mut self) -> Vec<String> {
            std::mem::take(&mut self.did)
        }
    }

    impl Pc for FakePc {
        fn apps(&mut self) -> Result<Vec<App>, Failure> {
            if self.no_menu {
                return Err(Failure("no Start menu".into()));
            }
            Ok(self.menu.clone())
        }
        fn windows(&mut self) -> Vec<isize> {
            self.windows.iter().map(|window| window.handle).collect()
        }
        fn is_visible(&mut self, window: isize) -> bool {
            self.window(window).visible
        }
        fn has_owner(&mut self, window: isize) -> bool {
            self.window(window).owner
        }
        fn extended_style(&mut self, window: isize) -> u32 {
            self.window(window).style
        }
        fn title_length(&mut self, window: isize) -> i32 {
            self.window(window).title
        }
        fn cloaked(&mut self, window: isize) -> Option<u32> {
            self.window(window).cloaked
        }
        fn process_id(&mut self, window: isize) -> u32 {
            self.window(window).pid
        }
        fn window_aumid(&mut self, window: isize) -> String {
            self.window(window).aumid.clone()
        }
        fn process_marks(&mut self, pid: u32) -> (String, String) {
            self.asked += 1;
            self.processes.get(&pid).cloned().unwrap_or_default()
        }
        fn focus(&mut self, window: isize) {
            if std::mem::take(&mut self.window(window).minimised) {
                self.did.push(format!("did\trestore\t{window}"));
            }
            self.did.push("did\talt\tdown".into());
            self.did.push("did\talt\tup".into());
            self.did.push(format!("did\tfront\t{window}"));
        }
        fn start(&mut self, command: &str) -> Result<(), Failure> {
            if self.refuses {
                return Err(Failure("refused".into()));
            }
            self.did.push(format!("did\tstart\t{command}"));
            Ok(())
        }
        fn icon(&mut self, id: &str) -> Result<Image, Failure> {
            match self.icons.get(id) {
                Some(Ok(image)) => Ok(image.clone()),
                Some(Err(why)) => Err(Failure(why.clone())),
                None => Err(Failure("no such app".into())),
            }
        }
        fn save(&mut self, image: &Image, out: &str) -> Result<(), Failure> {
            if self.refuses {
                return Err(Failure("refused".into()));
            }
            self.did.push(format!(
                "did\tsave\t{out}\t{}\t{}\t{}",
                image.width,
                image.height,
                hex(&image.pixels)
            ));
            Ok(())
        }
        fn say(&mut self, line: &str) {
            self.did.push(format!("say\t{line}"));
        }
    }

    /// What was said or done, so that two of them are equal when they mean the same: the order of the fields does not
    /// count, and of what went wrong only what it went wrong with.
    fn meaning(did: &str) -> String {
        let Some(line) = did.strip_prefix("say\t") else {
            return did.into();
        };
        // true and false are all the same to the parser.
        let line = line.replace("\"ok\":true", "\"ok\":\"yes\"");
        let line = line.replace("\"ok\":false", "\"ok\":\"no\"");
        let Json::Object(mut fields) = Json::parse(&line).unwrap() else {
            panic!("not an object: {line}");
        };
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, value) in &mut fields {
            match value {
                Json::Text(text) if name == "msg" => {
                    if text.starts_with("error: ") {
                        *text = "error".into();
                    } else if let Some((what, _)) = text.split_once(": ") {
                        if what.starts_with("icon failed for ") {
                            *text = what.into();
                        }
                    }
                }
                Json::List(apps) if name == "apps" => {
                    for app in apps {
                        if let Json::Object(fields) = app {
                            fields.sort_by(|a, b| a.0.cmp(&b.0));
                        }
                    }
                }
                _ => {}
            }
        }
        format!("{fields:?}")
    }

    #[test]
    fn whole_sessions_go_as_with_the_script() {
        let mut lines: VecDeque<Vec<&str>> =
            golden().skip_while(|part| part[0] != "session").collect();
        let (mut sessions, mut answers) = (0, 0);
        while let Some(part) = lines.pop_front() {
            let name = part[1];
            let mut pc = FakePc::default();
            let mut launcher = Launcher::new(broad_folders(|name| {
                let places = golden().filter(|part| part[0] == "place" && part[1] == name);
                places.last().map(|part| part[2].to_string())
            }));
            pc.say(&log_line(STARTED));
            let mut step = vec!["the start"];
            loop {
                // What the script said and did after that step.
                let mut theirs = Vec::new();
                while let Some(part) = lines
                    .front()
                    .filter(|part| matches!(part[0], "say" | "did"))
                {
                    let did = meaning(&part.join("\t"));
                    // Making the icon's folder is part of saving here (write_whole).
                    if part[1] != "folder" {
                        // The one line that the script does not have: Windows has no icon for an app.
                        let no_icon = icon_line(Some("none"), false);
                        if did == meaning(&format!("say\t{no_icon}")) {
                            theirs.push(meaning(&format!(
                                "say\t{}",
                                log_line("icon failed for none: ")
                            )));
                        }
                        theirs.push(did);
                    }
                    lines.pop_front();
                }
                let ours: Vec<String> = pc.taken().iter().map(|did| meaning(did)).collect();
                assert_eq!(ours, theirs, "session {name}, after {step:?}");
                answers += theirs.len();

                // What happens next: things on the PC, up to a line or a wait.
                while lines.front().is_some_and(|part| pc.becomes(part)) {
                    lines.pop_front();
                }
                match lines.front().map(|part| part[0]) {
                    None | Some("session") => break,
                    _ => step = lines.pop_front().unwrap(),
                }
                match step[..] {
                    ["tick"] => {}
                    ["line", line] => launcher.line(&mut pc, line),
                    _ => panic!("an unknown line in the golden file: {step:?}"),
                }
                launcher.look(&mut pc);
            }
            sessions += 1;
        }
        assert!(sessions >= 38 && answers > 300, "{sessions} {answers}");
    }

    // ---------- the lines ----------

    #[test]
    fn commands_are_read() {
        let text = |text: &str| Some(text.to_string());
        for (line, command) in [
            (r#"{"cmd":"apps"}"#, Command::Apps),
            (
                r#"{"cmd":"watch","ids":["a","B c"]}"#,
                Command::Watch(vec!["a".into(), "B c".into()]),
            ),
            (r#"{"cmd":"watch","ids":[]}"#, Command::Watch(vec![])),
            (
                r#"{"cmd":"icon","id":"é","out":"C:\\x\\1.png"}"#,
                Command::Icon {
                    id: text("é"),
                    out: text(r"C:\x\1.png"),
                },
            ),
            (
                r#"{"cmd":"launch","id":"a b"}"#,
                Command::Launch("a b".into()),
            ),
        ] {
            assert_eq!(parse_command(line), Ok(Some(command)), "{line}");
            assert_eq!(
                parse_command(&format!("{line}\r\n")).map(|found| found.is_some()),
                Ok(true)
            );
        }
    }

    #[test]
    fn what_ended_the_script_is_passed_over() {
        // Only the ids that are text count.
        for (line, ids) in [
            (r#"{"cmd":"watch"}"#, &[][..]),
            (r#"{"cmd":"watch","ids":null}"#, &[]),
            (r#"{"cmd":"watch","ids":[null]}"#, &[]),
            (r#"{"cmd":"watch","ids":[5,"a",["b"],{}]}"#, &["a"]),
        ] {
            let ids = ids.iter().map(|id| id.to_string()).collect();
            assert_eq!(parse_command(line), Ok(Some(Command::Watch(ids))), "{line}");
        }
        // A target that is no path. It is not taken for anything.
        for target in [
            "C:\\",
            "C:\\a|b\\c.exe",
            "C:\\a\"b\\c.exe",
            "C:\\a\tb\\c.exe",
            "c:\\<a>\\b.exe",
        ] {
            let marks = Marks::new(&app("x", target), &[]);
            assert_eq!(marks.below, None, "{target}");
            assert_eq!(marks.exe, Some(target.to_lowercase()));
        }
    }

    #[test]
    fn a_line_goes_out_as_one_line_of_json() {
        let odd = App {
            id: "a\\b".into(),
            name: "\"Ü\"\n\u{2028}日本".into(),
            target: String::new(),
        };
        assert_eq!(
            apps_line(&[app("x", "C:\\x.exe"), odd]),
            "{\"type\":\"apps\",\"apps\":[{\"id\":\"x\",\"name\":\"x\",\"target\":\"C:\\\\x.exe\"},{\"id\":\"a\\\\b\",\"name\":\"\\\"Ü\\\"\\n\\u2028日本\",\"target\":\"\"}]}"
        );
        assert_eq!(apps_line(&[]), r#"{"type":"apps","apps":[]}"#);
        assert_eq!(running_line(&[]), r#"{"type":"running","ids":[]}"#);
        assert_eq!(
            running_line(&["a\"".into(), "B".into()]),
            r#"{"type":"running","ids":["a\"","B"]}"#
        );
        assert_eq!(
            icon_line(Some("é"), true),
            r#"{"type":"icon","id":"é","ok":true}"#
        );
        assert_eq!(
            icon_line(None, false),
            r#"{"type":"icon","id":null,"ok":false}"#
        );
    }

    #[test]
    fn launcher_takes_no_arguments() {
        let parse = |args: &[&str]| parse_args(args.iter().map(|arg| arg.to_string()));
        assert_eq!(parse(&[]), Ok(()));
        assert!(parse(&["apps"]).unwrap_err().contains("\"apps\""));
    }

    // ---------- what goes wrong ----------

    fn said(pc: &mut FakePc) -> Vec<String> {
        pc.taken()
            .iter()
            .map(|did| did.trim_start_matches("say\t").to_string())
            .collect()
    }

    #[test]
    fn a_start_menu_that_can_not_be_read_is_said_once_while_apps_are_watched_and_tried_again() {
        let mut pc = FakePc {
            no_menu: true,
            ..Default::default()
        };
        let mut launcher = Launcher::new(vec![]);
        let failed = log_line("error: no Start menu");
        launcher.line(&mut pc, r#"{"cmd":"watch","ids":["player"]}"#);
        launcher.look(&mut pc);
        assert_eq!(said(&mut pc), [failed.clone(), running_line(&[])]);
        for _ in 0..100 {
            launcher.look(&mut pc);
        }
        assert_eq!(said(&mut pc), [""; 0]);
        // Whoever asks for the list, or to open one, is told every time.
        launcher.line(&mut pc, r#"{"cmd":"apps"}"#);
        launcher.line(&mut pc, r#"{"cmd":"launch","id":"player"}"#);
        assert_eq!(said(&mut pc), [failed.clone(), failed.clone()]);
        // It is back, and the next look finds the app.
        pc.no_menu = false;
        pc.becomes(&["app", "Player", "Player", ""]);
        pc.becomes(&["window", "1", "1", "0", "0", "5", "0", "0", "1", "Player"]);
        launcher.look(&mut pc);
        assert_eq!(said(&mut pc), [running_line(&["player".into()])]);
        // One that fails again later leaves what was known.
        pc.no_menu = true;
        launcher.line(&mut pc, r#"{"cmd":"apps"}"#);
        launcher.look(&mut pc);
        assert_eq!(said(&mut pc), [failed.as_str()]);
        // And is news again, once, to who watches while nothing is known.
        pc.no_menu = false;
        pc.becomes(&["apps"]);
        launcher.line(&mut pc, r#"{"cmd":"apps"}"#);
        said(&mut pc);
        pc.no_menu = true;
        launcher.look(&mut pc);
        launcher.look(&mut pc);
        assert_eq!(said(&mut pc), [failed, running_line(&[])]);
    }

    #[test]
    fn an_app_or_an_icon_that_fails_is_logged() {
        let mut pc = FakePc {
            refuses: true,
            ..Default::default()
        };
        pc.becomes(&["app", "Player", "Player", ""]);
        pc.becomes(&["image", "Player", "0", "1", "1", "00000000"]);
        let mut launcher = Launcher::new(vec![]);
        launcher.line(&mut pc, r#"{"cmd":"launch","id":"player"}"#);
        launcher.line(&mut pc, r#"{"cmd":"icon","id":"Player","out":"x.png"}"#);
        launcher.line(&mut pc, r#"{"cmd":"icon","id":"Player"}"#);
        launcher.line(&mut pc, r#"{"cmd":"icon"}"#);
        assert_eq!(
            said(&mut pc),
            [
                log_line("error: refused"),
                log_line("icon failed for Player: refused"),
                icon_line(Some("Player"), false),
                log_line("icon failed for Player: it needs an id and a file"),
                icon_line(Some("Player"), false),
                log_line("icon failed for : it needs an id and a file"),
                icon_line(None, false),
            ]
        );
    }

    #[test]
    fn a_process_is_asked_once_however_many_windows_it_has() {
        let mut pc = FakePc::default();
        pc.becomes(&["process", "9", "C:\\a\\B.exe", "Maker.App"]);
        for handle in ["1", "2", "3"] {
            pc.becomes(&[
                "window",
                handle,
                "1",
                "0",
                "0",
                "5",
                "0",
                "0",
                "9",
                if handle == "2" { "Own" } else { "" },
            ]);
        }
        let open = open_windows(&mut pc);
        assert_eq!(pc.asked, 1);
        assert_eq!(
            open,
            [
                Window::new(1, "maker.app", "c:\\a\\b.exe"),
                Window::new(2, "own", "c:\\a\\b.exe"),
                Window::new(3, "maker.app", "c:\\a\\b.exe")
            ]
        );
    }

    #[test]
    fn a_picture_of_any_size_is_finished_without_a_panic() {
        for size in 0..9 {
            finish_icon(&mut vec![7; size]);
        }
    }

    // ---------- files ----------

    #[test]
    fn an_icon_is_written_with_its_folder_and_replaces_the_one_before() {
        let folder = std::env::temp_dir().join(format!("edge-launcher-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let file = folder.join("Ü b").join("x.png");
        let out = file.to_str().unwrap();
        write_whole(out, b"one").unwrap();
        write_whole(out, b"two").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two");
        // It gets its name when all of it is there, and not before: with the unfinished one in the way, no icon changes.
        let blocked = folder.join("Ü b").join("x.png.part");
        fs::create_dir(&blocked).unwrap();
        assert!(write_whole(out, b"four").is_err());
        assert_eq!(fs::read(&file).unwrap(), b"two");
        fs::remove_dir(&blocked).unwrap();
        // Where a folder is in the way nothing is left behind.
        let taken = folder.join("taken");
        fs::create_dir_all(taken.join("x")).unwrap();
        assert!(write_whole(taken.to_str().unwrap(), b"three").is_err());
        let mut left: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["taken", "Ü b"]);
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }
}
