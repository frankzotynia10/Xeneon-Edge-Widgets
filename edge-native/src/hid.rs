// The PC as the battery scan sees it (battery.rs): the registry's list of HID devices, the devices themselves, and
// Windows' list of Bluetooth LE devices. Every function here is one call to Windows, or the few that belong
// together, and decides nothing: which devices are asked, and what, is all in battery.rs.

use std::time::Instant;

use windows::core::{GUID, HSTRING, PWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW, DIGCF_ALLCLASSES, DIGCF_PRESENT,
    SP_DEVINFO_DATA,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetFeature, HidD_GetPreparsedData, HidD_GetProductString,
    HidD_SetFeature, HidP_GetCaps, HIDP_CAPS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Devices::Properties::DEVPROPTYPE;
use windows::Win32::Foundation::{
    CloseHandle, DEVPROPKEY, ERROR_IO_PENDING, ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_SHARE_MODE,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use crate::battery::{BluetoothDevice, Caps, Hid};
use crate::failure::Failure;

/// Windows keeps a Bluetooth LE device's battery level, 0-100 in one byte, under this key.
const BATTERY_LEVEL: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5),
    pid: 2,
};
/// A device's name as Windows shows it (DEVPKEY_Device_FriendlyName).
const FRIENDLY_NAME: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
    pid: 14,
};
/// A report that a device does not take within this time is given up on. The script waits for as long as it takes,
/// which with a device that hangs is for ever.
const WRITE_WAIT_MS: u32 = 1000;

// Two of Windows' structures are read, or filled in, field by field, so the fields have to be where Windows' headers
// put them. Checked when this is compiled:
//   HIDP_CAPS (hidpi.h): 32 numbers of 16 bits. Usage, UsagePage, then the lengths of an input, an output and a
//   feature report.
//   SP_DEVINFO_DATA (setupapi.h), on 64-bit Windows: cbSize (4 bytes), ClassGuid (16), DevInst (4) and, at the next
//   multiple of 8, Reserved (8). SetupDiEnumDeviceInfo refuses one whose cbSize is not these 32.
const _: () = {
    assert!(std::mem::size_of::<HIDP_CAPS>() == 64);
    assert!(std::mem::offset_of!(HIDP_CAPS, Usage) == 0);
    assert!(std::mem::offset_of!(HIDP_CAPS, UsagePage) == 2);
    assert!(std::mem::offset_of!(HIDP_CAPS, InputReportByteLength) == 4);
    assert!(std::mem::offset_of!(HIDP_CAPS, OutputReportByteLength) == 6);
    assert!(std::mem::offset_of!(HIDP_CAPS, FeatureReportByteLength) == 8);
};
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<SP_DEVINFO_DATA>() == 32);
    assert!(std::mem::offset_of!(SP_DEVINFO_DATA, cbSize) == 0);
    assert!(std::mem::offset_of!(SP_DEVINFO_DATA, ClassGuid) == 4);
    assert!(std::mem::offset_of!(SP_DEVINFO_DATA, DevInst) == 20);
    assert!(std::mem::offset_of!(SP_DEVINFO_DATA, Reserved) == 24);
};

/// An open device, or an event. Closed when it is dropped.
pub struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// A read that Windows has not finished. Windows writes to both fields until then, so they stay where they are
/// (in a Box) and are not let go of before it is done.
struct Pending {
    overlapped: OVERLAPPED,
    report: Vec<u8>,
}

/// An open device whose reports are read with a time limit: one read stays outstanding between calls.
pub struct Channel {
    device: Handle,
    input_len: usize,
    /// Set by Windows when the outstanding read is done.
    read_done: Option<Handle>,
    /// Set by Windows when a write is done.
    write_done: Option<Handle>,
    pending: Option<Box<Pending>>,
}

impl Channel {
    /// Gives up the outstanding read, and waits until Windows has let go of its buffer.
    fn cancel_read(&mut self) {
        if let Some(pending) = self.pending.take() {
            let mut read = 0u32;
            // SAFETY: the read was started on this device with this OVERLAPPED. Once it is cancelled (or was done
            // already) GetOverlappedResult returns, and only then is the buffer dropped.
            unsafe {
                let _ = CancelIoEx(self.device.0, Some(&pending.overlapped));
                let _ = GetOverlappedResult(self.device.0, &pending.overlapped, &mut read, true);
            }
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.cancel_read();
    }
}

/// An event that stays set until it is reset, not set to begin with.
fn event() -> Option<Handle> {
    // SAFETY: a plain call; the handle is closed when it is dropped.
    unsafe { CreateEventW(None, true, false, None) }
        .ok()
        .map(Handle)
}

fn is_pending(error: &windows::core::Error) -> bool {
    error.code() == ERROR_IO_PENDING.to_hresult()
}

/// Text up to its first NUL.
fn until_nul(units: &[u16]) -> String {
    let len = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

/// Text as Windows keeps it in a device's properties: two bytes for each UTF-16 unit, the low one first. A byte that
/// is left over is not text.
fn text_of(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16_lossy(&units)
}

/// What battery.rs wants to know of what Windows says about a HID interface.
fn caps_of(caps: &HIDP_CAPS) -> Caps {
    Caps {
        usage: caps.Usage,
        usage_page: caps.UsagePage,
        input_len: caps.InputReportByteLength,
        output_len: caps.OutputReportByteLength,
        feature_len: caps.FeatureReportByteLength,
    }
}

/// An empty SP_DEVINFO_DATA for SetupDiEnumDeviceInfo to fill in, which has to say how long it is.
fn device_info() -> SP_DEVINFO_DATA {
    SP_DEVINFO_DATA {
        cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    }
}

/// The real PC.
pub struct Windows {
    started: Instant,
}

impl Windows {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
        }
    }
}

impl Hid for Windows {
    type Handle = Handle;
    type Channel = Channel;

    fn sub_keys(&mut self, key: &str) -> Option<Vec<String>> {
        let mut names = Vec::new();
        // SAFETY: the key is closed again, and the buffer is as long as the call is told. A key's name has 255
        // characters at most.
        unsafe {
            let mut opened = HKEY::default();
            if RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                &HSTRING::from(key),
                None,
                KEY_READ,
                &mut opened,
            ) != ERROR_SUCCESS
            {
                return None;
            }
            let mut index = 0;
            loop {
                let mut name = [0u16; 256];
                let mut len = name.len() as u32;
                let found = RegEnumKeyExW(
                    opened,
                    index,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                );
                if found != ERROR_SUCCESS {
                    break;
                }
                names.push(String::from_utf16_lossy(
                    &name[..(len as usize).min(name.len())],
                ));
                index += 1;
            }
            let _ = RegCloseKey(opened);
        }
        Some(names)
    }

    fn create_file(
        &mut self,
        path: &str,
        access: u32,
        share: u32,
        disposition: u32,
        flags: u32,
    ) -> Option<Handle> {
        // SAFETY: a plain call; the handle is closed when it is dropped.
        unsafe {
            CreateFileW(
                &HSTRING::from(path),
                access,
                FILE_SHARE_MODE(share),
                None,
                FILE_CREATION_DISPOSITION(disposition),
                FILE_FLAGS_AND_ATTRIBUTES(flags),
                None,
            )
        }
        .ok()
        .map(Handle)
    }

    fn set_feature(&mut self, device: &Handle, report: &[u8]) -> bool {
        // SAFETY: the report is read for as many bytes as it has.
        unsafe { HidD_SetFeature(device.0, report.as_ptr().cast(), report.len() as u32) != 0 }
    }

    fn get_feature(&mut self, device: &Handle, report: &mut [u8]) -> bool {
        // SAFETY: the report is written for as many bytes as it has.
        unsafe { HidD_GetFeature(device.0, report.as_mut_ptr().cast(), report.len() as u32) != 0 }
    }

    fn product(&mut self, device: &Handle, bytes: u32) -> String {
        let mut name = vec![0u16; bytes as usize / 2];
        let bytes = (name.len() * 2) as u32;
        // SAFETY: the buffer has the bytes the call is told.
        if unsafe { HidD_GetProductString(device.0, name.as_mut_ptr().cast(), bytes) } == 0 {
            return String::new();
        }
        until_nul(&name)
    }

    fn caps(&mut self, device: &Handle) -> Caps {
        let mut caps = HIDP_CAPS::default();
        // SAFETY: what HidD_GetPreparsedData hands out is only read, and freed once.
        unsafe {
            let mut parsed = PHIDP_PREPARSED_DATA::default();
            if HidD_GetPreparsedData(device.0, &mut parsed) != 0 {
                let _ = HidP_GetCaps(parsed, &mut caps);
                let _ = HidD_FreePreparsedData(parsed);
            }
        }
        caps_of(&caps)
    }

    fn sleep(&mut self, ms: u32) {
        std::thread::sleep(std::time::Duration::from_millis(u64::from(ms)));
    }

    fn now_ms(&mut self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn channel(&mut self, device: Handle, input_len: usize) -> Channel {
        Channel {
            device,
            input_len,
            read_done: event(),
            write_done: event(),
            pending: None,
        }
    }

    fn write(&mut self, channel: &mut Channel, report: &[u8]) -> Result<(), String> {
        let Some(done) = &channel.write_done else {
            return Err("no event to wait for the device with".into());
        };
        let mut overlapped = OVERLAPPED {
            hEvent: done.0,
            ..Default::default()
        };
        let mut written = 0u32;
        // SAFETY: `report` and `overlapped` are in use by Windows until the write is done. Every way out of this
        // block comes after that: the write was done at once, or failed to start, or GetOverlappedResult has
        // said so, waiting for it where it was cancelled.
        let sent = unsafe {
            match WriteFile(channel.device.0, Some(report), None, Some(&mut overlapped)) {
                Ok(()) => Ok(()),
                Err(error) if is_pending(&error) => {
                    if WaitForSingleObject(done.0, WRITE_WAIT_MS) == WAIT_OBJECT_0 {
                        GetOverlappedResult(channel.device.0, &overlapped, &mut written, false)
                    } else {
                        let _ = CancelIoEx(channel.device.0, Some(&overlapped));
                        let _ =
                            GetOverlappedResult(channel.device.0, &overlapped, &mut written, true);
                        return Err(format!(
                            "a device did not take a report within {WRITE_WAIT_MS} ms"
                        ));
                    }
                }
                Err(error) => Err(error),
            }
        };
        sent.map_err(|error| {
            let Failure(why) = error.into();
            format!("a device did not take a report: {why}")
        })
    }

    fn read(&mut self, channel: &mut Channel, timeout_ms: u32) -> Option<Vec<u8>> {
        let done = channel.read_done.as_ref()?.0;
        if channel.pending.is_none() {
            if channel.input_len == 0 {
                return Some(Vec::new());
            }
            let mut pending = Box::new(Pending {
                overlapped: OVERLAPPED {
                    hEvent: done,
                    ..Default::default()
                },
                report: vec![0u8; channel.input_len],
            });
            // SAFETY: the buffer and the OVERLAPPED are in a Box that is kept until Windows is done with them:
            // in `channel.pending` while the read is outstanding, and cancel_read waits before it drops them.
            let started = unsafe {
                ReadFile(
                    channel.device.0,
                    Some(&mut pending.report[..]),
                    None,
                    Some(&mut pending.overlapped),
                )
            };
            match started {
                // Done at once.
                Ok(()) => return Some(std::mem::take(&mut pending.report)),
                Err(error) if is_pending(&error) => channel.pending = Some(pending),
                Err(_) => return None,
            }
        }
        // SAFETY: a plain wait on our own event.
        let waited = unsafe { WaitForSingleObject(done, timeout_ms) };
        if waited == WAIT_TIMEOUT {
            // Still outstanding: the next read goes on waiting for the same report.
            return None;
        }
        if waited != WAIT_OBJECT_0 {
            channel.cancel_read();
            return None;
        }
        let mut pending = channel.pending.take()?;
        let mut read = 0u32;
        // SAFETY: the read is done (its event is set), so this only fetches how it went.
        let finished =
            unsafe { GetOverlappedResult(channel.device.0, &pending.overlapped, &mut read, false) };
        // A report that is shorter than the room for it leaves the rest 0, as in the script.
        finished.ok().map(|()| std::mem::take(&mut pending.report))
    }

    fn bluetooth(&mut self) -> Vec<BluetoothDevice> {
        let mut devices = Vec::new();
        // SAFETY: the list is destroyed again; every buffer is as long as its call is told.
        unsafe {
            let Ok(list) = SetupDiGetClassDevsW(
                None,
                &HSTRING::from("BTHLE"),
                None,
                DIGCF_PRESENT | DIGCF_ALLCLASSES,
            ) else {
                return devices;
            };
            let mut index = 0;
            loop {
                let mut device = device_info();
                if SetupDiEnumDeviceInfo(list, index, &mut device).is_err() {
                    break;
                }
                index += 1;
                let mut kind = DEVPROPTYPE::default();
                let mut size = 0u32;
                let mut level = [0u8; 4];
                if SetupDiGetDevicePropertyW(
                    list,
                    &device,
                    &BATTERY_LEVEL,
                    &mut kind,
                    Some(&mut level),
                    Some(&mut size),
                    0,
                )
                .is_err()
                {
                    continue;
                }
                let mut name = [0u8; 512];
                let name = SetupDiGetDevicePropertyW(
                    list,
                    &device,
                    &FRIENDLY_NAME,
                    &mut kind,
                    Some(&mut name),
                    Some(&mut size),
                    0,
                )
                .is_ok()
                // The text with the NUL that ends it, as the script reads it.
                .then(|| text_of(&name[..(size as usize).min(name.len())]));
                let mut instance = [0u16; 512];
                let _ = SetupDiGetDeviceInstanceIdW(list, &device, Some(&mut instance), None);
                devices.push(BluetoothDevice {
                    level: level[0],
                    name,
                    instance_id: until_nul(&instance),
                });
            }
            let _ = SetupDiDestroyDeviceInfoList(list);
        }
        devices
    }
}

// No test opens a device or writes to one. The registry is only read, and so is Windows' list of Bluetooth devices.
// The reads and writes with a time limit, which no test can run against a mouse, are run for real on a pipe of
// Windows' own: it takes overlapped reads and writes as a device does.
//
// What stays unproven without a device, because only a HID device answers these calls: that HidD_SetFeature and
// HidD_GetFeature hand a device all of a report and take all of its answer, HidD_GetProductString's name,
// HidD_GetPreparsedData and HidP_GetCaps filling in HIDP_CAPS, CreateFileW opening a HID device with each kind of
// access, and the properties of a Bluetooth device that is there. What these are asked, and what is made of their
// answers, is in battery.rs, which is tested against the script's record.
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};
    use windows::Win32::System::Threading::INFINITE;

    #[test]
    fn the_bluetooth_keys_are_the_scripts() {
        // batKey.fmtid = new Guid("104EA319-6EE2-4701-BD47-8DDBF425BBE5"); batKey.pid = 2;
        assert_eq!(
            format!("{:?}", BATTERY_LEVEL.fmtid),
            "104EA319-6EE2-4701-BD47-8DDBF425BBE5"
        );
        assert_eq!(BATTERY_LEVEL.pid, 2);
        // nameKey.fmtid = new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"); nameKey.pid = 14;
        assert_eq!(
            format!("{:?}", FRIENDLY_NAME.fmtid),
            "A45C254E-DF1C-4EFD-8020-67D146A850E0"
        );
        assert_eq!(FRIENDLY_NAME.pid, 14);
        // SetupDiGetClassDevs(IntPtr.Zero, "BTHLE", IntPtr.Zero, 0x2 | 0x4 /* PRESENT | ALLCLASSES */);
        assert_eq!((DIGCF_PRESENT | DIGCF_ALLCLASSES).0, 0x2 | 0x4);
    }

    #[test]
    fn text_ends_at_its_first_nul() {
        let units: Vec<u16> = "Razer Viper\0\0junk".encode_utf16().collect();
        assert_eq!(until_nul(&units), "Razer Viper");
        assert_eq!(until_nul(&[]), "");
        assert_eq!(until_nul(&[0, 65]), "");
        assert_eq!(until_nul(&[65, 66]), "AB");
    }

    #[test]
    fn the_registry_tells_the_keys_under_a_key() {
        let mut pc = Windows::new();
        // Every Windows has this one, with the devices that have no bus under "ROOT".
        let keys = pc
            .sub_keys(r"SYSTEM\CurrentControlSet\Enum")
            .expect("the key is there");
        assert!(
            keys.iter().any(|key| key.eq_ignore_ascii_case("ROOT")),
            "{keys:?}"
        );
        assert!(keys
            .iter()
            .all(|key| !key.is_empty() && !key.contains('\0')));
        // A key that is not there: a PC that never had a HID device has no Enum\HID.
        assert_eq!(
            pc.sub_keys(r"SYSTEM\CurrentControlSet\Enum\No Such Bus"),
            None
        );
    }

    #[test]
    fn a_device_that_is_not_there_does_not_open() {
        let mut pc = Windows::new();
        let path = r"\\?\HID#VID_0000&PID_0000&MI_00#0&00000000&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert!(pc
            .create_file(path, 0xC000_0000, 3, 3, 0x4000_0000)
            .is_none());
        assert!(pc.create_file(path, 0, 3, 3, 0).is_none());
    }

    /// The two ends of a pipe, as channels with reports of `report` bytes. The pipe holds `room` bytes: what is
    /// written beyond that waits until the other end reads.
    fn pipe(pc: &mut Windows, report: usize, room: u32) -> (Channel, Channel) {
        static PIPES: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            r"\\.\pipe\edge-native-test-{}-{}",
            std::process::id(),
            PIPES.fetch_add(1, Ordering::Relaxed)
        );
        // SAFETY: a plain call; the handle is closed when the channel is dropped.
        let far = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(&name),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE,
                1,
                room,
                room,
                0,
                None,
            )
        };
        assert!(!far.is_invalid(), "the pipe is made");
        // The near end is opened the way a vendor channel is: read and write access, overlapped.
        let near = pc
            .create_file(&name, 0xC000_0000, 3, 3, 0x4000_0000)
            .expect("the pipe opens");
        (pc.channel(Handle(far), report), pc.channel(near, report))
    }

    #[test]
    fn a_read_waits_as_long_as_it_is_told_and_a_report_that_comes_later_is_not_lost() {
        let mut pc = Windows::new();
        let (mut far, mut near) = pipe(&mut pc, 8, 64);
        // Nothing comes: the read gives up after its time, and stays outstanding.
        let before = Instant::now();
        assert_eq!(pc.read(&mut near, 120), None);
        let waited = before.elapsed();
        assert!(
            waited >= Duration::from_millis(100) && waited < Duration::from_secs(5),
            "{waited:?}"
        );
        // The report comes after the time was up: the next read has it.
        assert_eq!(pc.write(&mut far, &[1, 2, 3, 4, 5, 6, 7, 8]), Ok(()));
        assert_eq!(pc.read(&mut near, 5000), Some(vec![1, 2, 3, 4, 5, 6, 7, 8]));
        // Two reports that are waiting are read one at a time, in order.
        assert_eq!(pc.write(&mut far, &[0x11; 8]), Ok(()));
        assert_eq!(pc.write(&mut far, &[0x22; 8]), Ok(()));
        assert_eq!(pc.read(&mut near, 5000), Some(vec![0x11; 8]));
        assert_eq!(pc.read(&mut near, 5000), Some(vec![0x22; 8]));
        assert_eq!(pc.read(&mut near, 20), None);
        // The other way.
        assert_eq!(pc.write(&mut near, &[9; 8]), Ok(()));
        assert_eq!(pc.read(&mut far, 5000), Some(vec![9; 8]));
        // A report shorter than the room for it: the rest stays 0.
        assert_eq!(pc.write(&mut far, &[7, 7, 7]), Ok(()));
        assert_eq!(pc.read(&mut near, 5000), Some(vec![7, 7, 7, 0, 0, 0, 0, 0]));
        // The channel is let go of with a read outstanding: that read is given up, and nothing hangs.
        assert_eq!(pc.read(&mut near, 20), None);
        assert!(near.pending.is_some());
        drop(near);
        drop(far);
    }

    #[test]
    fn a_channel_without_input_reports_reads_nothing_and_does_not_wait() {
        let mut pc = Windows::new();
        let (_far, mut near) = pipe(&mut pc, 0, 64);
        let before = Instant::now();
        assert_eq!(pc.read(&mut near, 5000), Some(Vec::new()));
        assert!(before.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_report_the_device_does_not_take_is_given_up_on_after_a_second() {
        assert_eq!(WRITE_WAIT_MS, 1000);
        // Not for ever, which is what the script's wait is.
        assert_ne!(WRITE_WAIT_MS, INFINITE);
        let mut pc = Windows::new();
        let (mut far, mut near) = pipe(&mut pc, 8, 16);
        // Nobody reads at the far end, so the pipe fills up, and then a write can't finish.
        let mut failed = None;
        for written in 0..100_000 {
            let before = Instant::now();
            if let Err(why) = pc.write(&mut near, &[0x55; 8]) {
                failed = Some((written, why, before.elapsed()));
                break;
            }
        }
        let (written, why, waited) = failed.expect("the pipe fills up");
        assert_eq!(why, "a device did not take a report within 1000 ms");
        assert!(
            waited >= Duration::from_millis(900) && waited < Duration::from_secs(10),
            "{waited:?}"
        );
        assert!(written >= 2, "{written}");
        // The report that was given up on was not sent later: the far end reads what was taken before it, whole.
        assert_eq!(pc.read(&mut far, 5000), Some(vec![0x55; 8]));
    }

    /// Ends the test run, with a line that says why, when a test is not over in time. A call to Windows that waits
    /// for ever can be failed in no other way: without this the tests would just never end.
    struct Watchdog(Arc<AtomicBool>);

    impl Drop for Watchdog {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    fn watchdog(test: &'static str) -> Watchdog {
        const LIMIT: Duration = Duration::from_secs(60);
        let over = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&over);
        std::thread::spawn(move || {
            let started = Instant::now();
            while !seen.load(Ordering::Relaxed) {
                if started.elapsed() >= LIMIT {
                    // Straight to stderr: what a test prints is kept back until it ends, and this one never does.
                    let _ = writeln!(
                        std::io::stderr(),
                        "{test}: not over after {LIMIT:?}, so something waits for ever"
                    );
                    std::process::exit(1);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        Watchdog(over)
    }

    #[test]
    fn a_report_that_was_given_up_on_is_never_sent_and_the_channel_still_works() {
        let _watchdog =
            watchdog("a_report_that_was_given_up_on_is_never_sent_and_the_channel_still_works");
        let mut pc = Windows::new();
        let (mut far, mut near) = pipe(&mut pc, 8, 16);
        // Nobody reads at the far end: reports are taken until the pipe is full, and the next is given up on.
        let mut taken = 0u8;
        let why = loop {
            match pc.write(&mut near, &[taken; 8]) {
                Ok(()) => taken += 1,
                Err(why) => break why,
            }
            assert!(taken < 100, "the pipe never fills up");
        };
        assert_eq!(why, "a device did not take a report within 1000 ms");
        // The write was taken back, not left waiting: the far end gets the reports that were taken, whole and in
        // order, and never the one that was given up on.
        for report in 0..taken {
            assert_eq!(pc.read(&mut far, 5000), Some(vec![report; 8]));
        }
        assert_eq!(pc.read(&mut far, 300), None);
        // The next report goes through, and arrives where that read is still waiting.
        assert_eq!(pc.write(&mut near, &[0xAA; 8]), Ok(()));
        assert_eq!(pc.read(&mut far, 5000), Some(vec![0xAA; 8]));
        assert_eq!(pc.read(&mut far, 100), None);
    }

    #[test]
    fn a_report_that_fails_while_it_is_waited_for_is_told_as_failed() {
        let _watchdog = watchdog("a_report_that_fails_while_it_is_waited_for_is_told_as_failed");
        let mut pc = Windows::new();
        // Nobody reads at the far end, so the pipe fills up, and then a report waits to be taken.
        let (_far, mut near) = pipe(&mut pc, 8, 16);
        // While one waits, Windows ends it with an error, as it does when a device is pulled out. Here that is
        // another thread taking back whatever is going on at this end of the pipe, four times a second.
        let device = near.device.0 .0 as usize;
        let over = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&over);
        let spoiler = std::thread::spawn(move || {
            while !seen.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
                // SAFETY: the handle is open until the test ends, which is after this thread has.
                let _ = unsafe { CancelIoEx(HANDLE(device as *mut _), None) };
            }
        });
        let mut taken = 0;
        let (sent, waited) = loop {
            let before = Instant::now();
            let sent = pc.write(&mut near, &[0x66; 8]);
            if sent.is_err() || taken == 20 {
                break (sent, before.elapsed());
            }
            taken += 1;
        };
        over.store(true, Ordering::Relaxed);
        spoiler.join().expect("the thread ends");
        // The one that was taken back is told as failed, with Windows' reason for it ("the I/O operation has been
        // aborted") as soon as Windows has one: it is not "ok", and not the second it would be waited for.
        let why = sent.expect_err("a report that was never taken went as sent");
        let reason = why
            .strip_prefix("a device did not take a report: ")
            .unwrap_or_else(|| panic!("{why}"));
        assert!(reason.ends_with("(0x800703E3)"), "{why}");
        assert!(waited < Duration::from_millis(900), "{waited:?}");
        assert!(taken >= 2, "{taken}");
    }

    #[test]
    fn a_read_that_ends_in_an_error_gives_no_report() {
        let _watchdog = watchdog("a_read_that_ends_in_an_error_gives_no_report");
        let mut pc = Windows::new();
        let (far, mut near) = pipe(&mut pc, 8, 64);
        // A read is outstanding when the other end goes away: Windows ends it with an error, and the buffer it
        // never filled is not taken for a report.
        assert_eq!(pc.read(&mut near, 20), None);
        assert!(near.pending.is_some());
        drop(far);
        let before = Instant::now();
        assert_eq!(pc.read(&mut near, 5000), None);
        assert!(near.pending.is_none());
        // The next read can't even start, and does not wait for what will never come.
        assert_eq!(pc.read(&mut near, 5000), None);
        assert!(near.pending.is_none());
        assert!(
            before.elapsed() < Duration::from_secs(4),
            "{:?}",
            before.elapsed()
        );
    }

    #[test]
    fn a_report_for_a_device_that_is_gone_is_refused_at_once_with_windows_reason() {
        let _watchdog =
            watchdog("a_report_for_a_device_that_is_gone_is_refused_at_once_with_windows_reason");
        let mut pc = Windows::new();
        let (far, mut near) = pipe(&mut pc, 8, 64);
        drop(far);
        let before = Instant::now();
        let why = pc
            .write(&mut near, &[1; 8])
            .expect_err("nobody is there to take it");
        // Windows' own words and number for it, and not the second that a report nobody takes is waited for.
        let reason = why
            .strip_prefix("a device did not take a report: ")
            .unwrap_or_else(|| panic!("{why}"));
        assert!(reason.ends_with(')') && reason.contains("(0x8007"), "{why}");
        assert!(
            before.elapsed() < Duration::from_millis(u64::from(WRITE_WAIT_MS) - 100),
            "{:?}",
            before.elapsed()
        );
    }

    #[test]
    fn a_channel_that_got_no_events_reads_and_writes_nothing() {
        let mut pc = Windows::new();
        // What `channel` makes when Windows has no event to give. Its device is never reached, so anything that
        // can be closed stands in for one.
        let mut without = Channel {
            device: event().expect("an event"),
            input_len: 8,
            read_done: None,
            write_done: None,
            pending: None,
        };
        assert_eq!(
            pc.write(&mut without, &[1; 8]),
            Err("no event to wait for the device with".to_string())
        );
        assert_eq!(pc.read(&mut without, 5000), None);
    }

    #[test]
    fn the_numbers_windows_gives_for_an_interface_go_to_the_fields_they_belong_in() {
        let windows = HIDP_CAPS {
            Usage: 0x0002,
            UsagePage: 0xFF00,
            InputReportByteLength: 21,
            OutputReportByteLength: 20,
            FeatureReportByteLength: 91,
            ..Default::default()
        };
        assert_eq!(
            caps_of(&windows),
            Caps {
                usage: 0x0002,
                usage_page: 0xFF00,
                input_len: 21,
                output_len: 20,
                feature_len: 91,
            }
        );
        // As Windows lays them out: five numbers of 16 bits at the start, in this order.
        let bytes: [u8; 64] = unsafe { std::mem::transmute(windows) };
        assert_eq!(bytes[..10], [0x02, 0x00, 0x00, 0xFF, 21, 0, 20, 0, 91, 0]);
        assert!(bytes[10..].iter().all(|&byte| byte == 0));
        assert_eq!(caps_of(&HIDP_CAPS::default()), Caps::default());
    }

    #[test]
    fn a_device_info_says_how_long_it_is() {
        let info = device_info();
        assert_eq!(info.cbSize as usize, std::mem::size_of::<SP_DEVINFO_DATA>());
        // 64-bit Windows, which is all the exe is built for: setupapi.h's 32 bytes.
        #[cfg(target_pointer_width = "64")]
        assert_eq!(info.cbSize, 32);
        assert_eq!((info.DevInst, info.Reserved), (0, 0));
    }

    #[test]
    fn a_propertys_bytes_are_utf16_with_the_low_byte_first() {
        // "Pulsar X2" and the NUL that ends it, as SetupDiGetDeviceProperty hands out a name.
        let bytes: Vec<u8> = "Pulsar X2\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(bytes[..4], [b'P', 0, b'u', 0]);
        assert_eq!(text_of(&bytes), "Pulsar X2\0");
        assert_eq!(
            text_of(&[0x3A, 0x26, 0x3D, 0xD8, 0x00, 0xDE]),
            "\u{263A}\u{1F600}"
        );
        // A byte that is left over is dropped, and half a pair becomes the replacement character.
        assert_eq!(text_of(&[b'A', 0, b'B']), "A");
        assert_eq!(text_of(&[0x3D, 0xD8]), "\u{FFFD}");
        assert_eq!(text_of(&[]), "");
    }

    #[test]
    fn the_bluetooth_devices_can_be_asked_for_on_any_pc() {
        let _watchdog = watchdog("the_bluetooth_devices_can_be_asked_for_on_any_pc");
        let mut pc = Windows::new();
        // None on a PC without Bluetooth. Where there are some, each has the id its address is read from.
        for device in pc.bluetooth() {
            assert!(
                !device.instance_id.is_empty() && !device.instance_id.contains('\0'),
                "{device:?}"
            );
        }
    }

    #[test]
    fn what_is_not_a_hid_device_answers_nothing() {
        let mut pc = Windows::new();
        let (far, _near) = pipe(&mut pc, 8, 64);
        let not_hid = &far.device;
        assert!(!pc.set_feature(not_hid, &[0u8; 91]));
        let mut report = [0u8; 91];
        assert!(!pc.get_feature(not_hid, &mut report));
        assert_eq!(report, [0u8; 91]);
        assert_eq!(pc.product(not_hid, 256), "");
        assert_eq!(pc.caps(not_hid), Caps::default());
    }

    #[test]
    fn the_clock_counts_milliseconds_and_sleep_sleeps() {
        let mut pc = Windows::new();
        let before = pc.now_ms();
        pc.sleep(60);
        let slept = pc.now_ms() - before;
        assert!((50..5000).contains(&slept), "{slept}");
    }
}
