// The names of running processes, the way the scripts see them. Shared by the audio bridge, the Deck's key sender and the
// App launcher's bridge.

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// A process's name the way the script sees it (.NET's Process.ProcessName): the file name of its exe, without
/// the folders and without ".exe".
pub fn image_name(path: &str) -> &str {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    match file.len().checked_sub(4) {
        Some(at) if file.is_char_boundary(at) && file[at..].eq_ignore_ascii_case(".exe") => {
            &file[..at]
        }
        _ => file,
    }
}

/// The path of a running process's exe, or None when Windows won't tell. `process` has to be open for that.
pub fn image_path(process: HANDLE) -> Option<String> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: the buffer is as long as the call is told. A handle that is not a process's is refused.
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    Some(String::from_utf16_lossy(
        &path[..(len as usize).min(path.len())],
    ))
}

/// The name of a running process, or None when it is gone.
pub fn process_name(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed again.
    let path = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .ok()
            .and_then(|process| {
                let path = image_path(process);
                let _ = CloseHandle(process);
                path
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

// Nothing here asks Windows about a process.
#[cfg(test)]
mod tests {
    use super::*;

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
}
