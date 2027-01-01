// Battery levels of wireless mice and keyboards, asked straight from the devices, like edge-dashboard/battery.cs.
// One scan gives one line: bats <id>|<0-100 or ->|<charging 0|1>|<name>;...   all devices seen so far
//   ids: razer:<pid>  logitech:<pid>:<slot>  pulsar:<pid>  bt:<address>
//   "-" = seen before but not answering now (off, asleep or out of range)
// Supported, as in the script:
//   Razer      USB receivers and cables: Razer's 90-byte feature report, class 0x07 (0x80 battery, 0x84 charging)
//   Logitech   Unifying, Bolt and Lightspeed receivers and cables: HID++ 2.0 (Unified Battery, Battery Status or
//              Battery Voltage)
//   Pulsar     4K/8K receivers: 17-byte report 0x08, command 0x04 (battery)
//   Bluetooth  any Bluetooth LE device Windows already reads a battery level from
//
// This code writes to mice and keyboards, so it is laid out to be checked. Every report that is ever written is made
// by one of three functions (razer_request, hidpp_request, pulsar_request), and nothing here touches the PC except
// through the Hid trait. The tests run the whole scan against the script's own record of what it asks a device and
// what it makes of the answers (testdata/deck-golden.txt): the same reports, to the same devices, in the same order.
// Only questions are sent, never settings.

use crate::text::{lower, upper};

/// Where Windows lists the HID devices it knows, plugged in or not.
const HID_KEY: &str = r"SYSTEM\CurrentControlSet\Enum\HID";
/// The HID device interface, which ends every HID device path.
const HID_INTERFACE: &str = "{4d1e55b2-f16f-11cf-88cb-001111000030}";

const RAZER: &str = "1532";
const LOGITECH: &str = "046D";
const PULSAR: &str = "3554";

// What a device is opened with: CreateFile's numbers, as the script has them.
const READ_WRITE: u32 = 0xC000_0000;
const NO_ACCESS: u32 = 0;
const SHARE_READ_WRITE: u32 = 3;
const OPEN_EXISTING: u32 = 3;
const OVERLAPPED: u32 = 0x4000_0000;
/// The room for a product name, in bytes, as the script asks for it.
const PRODUCT_BYTES: u32 = 256;

/// What Windows says a HID interface is and how long its reports are.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Caps {
    pub usage: u16,
    pub usage_page: u16,
    pub input_len: u16,
    pub output_len: u16,
    pub feature_len: u16,
}

/// A Bluetooth LE device that Windows has a battery level for.
#[derive(Debug, Clone, PartialEq)]
pub struct BluetoothDevice {
    pub level: u8,
    /// Its name as Windows keeps it, or None when it has none.
    pub name: Option<String>,
    pub instance_id: String,
}

/// Everything a scan needs from the PC. The real one is in hid.rs; the tests have one that plays back the script's
/// record. Each call is one call to Windows, with the numbers the script passes.
pub trait Hid {
    /// An open device. Closed when it is dropped.
    type Handle;
    /// An open device that reports are written to and read from. Closed when it is dropped.
    type Channel;
    /// The names of the keys under a registry key of this PC (HKEY_LOCAL_MACHINE), or None when it can't be read.
    fn sub_keys(&mut self, key: &str) -> Option<Vec<String>>;
    /// CreateFile. None when the device can't be opened.
    fn create_file(
        &mut self,
        path: &str,
        access: u32,
        share: u32,
        disposition: u32,
        flags: u32,
    ) -> Option<Self::Handle>;
    /// HidD_SetFeature: writes one feature report. False when the device did not take it.
    fn set_feature(&mut self, device: &Self::Handle, report: &[u8]) -> bool;
    /// HidD_GetFeature: reads one feature report into `report`. False when the device gave none.
    fn get_feature(&mut self, device: &Self::Handle, report: &mut [u8]) -> bool;
    /// HidD_GetProductString with room for `bytes` bytes. Empty when the device has no name.
    fn product(&mut self, device: &Self::Handle, bytes: u32) -> String;
    /// HidP_GetCaps. All zero when Windows can't say.
    fn caps(&mut self, device: &Self::Handle) -> Caps;
    fn sleep(&mut self, ms: u32);
    /// A clock in milliseconds, for giving up on a device that does not answer.
    fn now_ms(&mut self) -> u64;
    /// Turns an open device into a channel whose input reports are `input_len` bytes long.
    fn channel(&mut self, device: Self::Handle, input_len: usize) -> Self::Channel;
    /// Writes one output report. Err when the device did not take it.
    fn write(&mut self, channel: &mut Self::Channel, report: &[u8]) -> Result<(), String>;
    /// The next input report, `input_len` bytes long, or None when none came within `timeout_ms`. A report that
    /// comes later is not lost: the next read gets it.
    fn read(&mut self, channel: &mut Self::Channel, timeout_ms: u32) -> Option<Vec<u8>>;
    /// The Bluetooth LE devices that are there and have a battery level.
    fn bluetooth(&mut self) -> Vec<BluetoothDevice>;
}

/// Why the look at one make of device ended early. The script ends it with an exception in the same places: the
/// devices of that make that were not asked yet are left out of this scan.
#[derive(Debug, PartialEq)]
struct Abort(String);

/// One device that was seen at some time since the start.
#[derive(Debug, Clone, PartialEq)]
struct Device {
    id: String,
    name: Option<String>,
    /// None while it is not answering.
    level: Option<u8>,
    charging: bool,
}

/// The devices seen so far, and which of a Razer device's interfaces answered last time.
#[derive(Debug, Default)]
pub struct Scanner {
    /// In the order they were first seen, which is the order they are listed in.
    seen: Vec<Device>,
    /// Razer product id -> the device path that answered.
    razer_paths: Vec<(String, String)>,
}

/// A name with the spaces around it taken off, as .NET's Trim does.
fn trimmed(name: &str) -> String {
    name.trim().to_string()
}

impl Scanner {
    pub fn new() -> Self {
        Self::default()
    }

    fn device(&mut self, id: &str) -> &mut Device {
        let at = match self.seen.iter().position(|device| device.id == id) {
            Some(at) => at,
            None => {
                self.seen.push(Device {
                    id: id.to_string(),
                    name: None,
                    level: None,
                    charging: false,
                });
                self.seen.len() - 1
            }
        };
        &mut self.seen[at]
    }

    /// A device answered. Its name is taken when it has one.
    fn found(&mut self, id: &str, name: Option<&str>, level: i32, charging: bool) {
        let device = self.device(id);
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            device.name = Some(trimmed(name));
        }
        device.level = Some(level.clamp(0, 100) as u8);
        device.charging = charging;
    }

    /// A known device that did not answer this time: listed with no level. Its name is only taken when it had none.
    fn asleep(&mut self, id: &str, name: Option<&str>) {
        let device = self.device(id);
        if device.name.is_none() {
            if let Some(name) = name.filter(|name| !name.is_empty()) {
                device.name = Some(trimmed(name));
            }
        }
    }

    /// A scan starts: no device has answered yet. Whether it is charging is not forgotten: a device that went to
    /// sleep on its charger still shows it.
    fn start(&mut self) {
        for device in &mut self.seen {
            device.level = None;
        }
    }

    /// Asks every device, and gives the line for stdout. `failed` is told why the look at a make of device ended
    /// early, when it did.
    pub fn scan<H: Hid>(&mut self, hid: &mut H, failed: &mut dyn FnMut(String)) -> String {
        self.start();
        if let Err(Abort(why)) = self.razer(hid) {
            failed(format!("Razer batteries: {why}"));
        }
        if let Err(Abort(why)) = self.logitech(hid) {
            failed(format!("Logitech batteries: {why}"));
        }
        if let Err(Abort(why)) = self.pulsar(hid) {
            failed(format!("Pulsar batteries: {why}"));
        }
        self.bluetooth(hid);
        self.line()
    }

    /// bats <id>|<0-100 or ->|<charging 0|1>|<name>;...
    fn line(&self) -> String {
        let mut line = String::from("bats ");
        for (at, device) in self.seen.iter().enumerate() {
            if at > 0 {
                line.push(';');
            }
            let name = device.name.as_deref().unwrap_or(&device.id);
            line.push_str(&device.id);
            line.push('|');
            match device.level {
                Some(level) => line.push_str(&level.to_string()),
                None => line.push('-'),
            }
            line.push('|');
            line.push(if device.charging { '1' } else { '0' });
            line.push('|');
            // "|" and ";" would cut the line in the wrong place, as the script knows. A line break would end it.
            line.extend(name.chars().map(|c| match c {
                '|' | ';' | '\r' | '\n' => ' ',
                c => c,
            }));
        }
        line
    }

    // ---------- Razer ----------

    /// Asks one interface of a Razer device. True when it is the one that talks: the mouse answered, or the
    /// receiver did for a mouse that is asleep.
    fn razer_read<H: Hid>(&mut self, hid: &mut H, pid: &str, path: &str) -> bool {
        // Feature reports work without read and write access.
        let Some(device) = open(hid, path, false) else {
            return false;
        };
        let id = format!("razer:{pid}");
        let mut echoed = false;
        // The transaction id differs between models.
        for transaction in RAZER_TRANSACTIONS {
            let Some(battery) = razer_ask(
                hid,
                &device,
                transaction,
                RAZER_POWER,
                RAZER_BATTERY,
                &mut echoed,
            ) else {
                continue;
            };
            let charging = razer_ask(
                hid,
                &device,
                transaction,
                RAZER_POWER,
                RAZER_CHARGING,
                &mut echoed,
            );
            let name = hid.product(&device, PRODUCT_BYTES);
            self.found(
                &id,
                Some(&name),
                razer_percent(battery[10]),
                charging.is_some_and(|reply| reply[10] == 1),
            );
            return true;
        }
        if echoed {
            // The receiver is there, the mouse is asleep.
            let name = hid.product(&device, PRODUCT_BYTES);
            self.asleep(&id, Some(&name));
        }
        echoed
    }

    fn razer<H: Hid>(&mut self, hid: &mut H) -> Result<(), Abort> {
        let mut by_pid: Vec<(String, Vec<String>)> = Vec::new();
        for (pid, path) in hid_paths(hid, RAZER)? {
            match by_pid.iter_mut().find(|(known, _)| *known == pid) {
                Some((_, paths)) => paths.push(path),
                None => by_pid.push((pid, vec![path])),
            }
        }
        for (pid, paths) in &by_pid {
            // The interface that answered last time is asked first, and alone when it answers again.
            let known = self
                .razer_paths
                .iter()
                .find(|(known, _)| known == pid)
                .map(|(_, path)| path.clone());
            if let Some(known) = &known {
                if self.razer_read(hid, pid, known) {
                    continue;
                }
            }
            for path in paths {
                if known.as_deref() != Some(path.as_str()) && self.razer_read(hid, pid, path) {
                    match self.razer_paths.iter_mut().find(|(known, _)| known == pid) {
                        Some((_, known)) => known.clone_from(path),
                        None => self.razer_paths.push((pid.clone(), path.clone())),
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    // ---------- Logitech (HID++ 2.0) ----------

    /// Asks one device on a HID++ channel for its battery. False when it has none to tell.
    fn hidpp_battery<H: Hid>(
        &mut self,
        hid: &mut H,
        channel: &mut H::Channel,
        device: u8,
        id: &str,
        fallback_name: &str,
    ) -> Result<bool, Abort> {
        // The first of the three battery features that the device has and answers for.
        let mut reading = None;
        for (feature, function, read) in [
            (UNIFIED_BATTERY, 1, unified_battery as Reading),
            (BATTERY_STATUS, 0, battery_status as Reading),
            (BATTERY_VOLTAGE, 0, battery_voltage as Reading),
        ] {
            let index = hidpp_feature(hid, channel, device, feature)?;
            if index == 0 {
                continue;
            }
            if let Some(reply) = hidpp(hid, channel, device, index, function, &[])? {
                reading = Some(read(&reply)?);
                break;
            }
        }
        let Some((level, charging)) = reading else {
            return Ok(false);
        };
        // A device is asked for its name once.
        let known = self
            .seen
            .iter()
            .find(|seen| seen.id == id)
            .and_then(|seen| seen.name.clone());
        let name = match known {
            Some(name) => name,
            None => hidpp_name(hid, channel, device)?.unwrap_or_else(|| fallback_name.to_string()),
        };
        self.found(id, Some(&name), level, charging);
        Ok(true)
    }

    fn logitech<H: Hid>(&mut self, hid: &mut H) -> Result<(), Abort> {
        for (pid, path) in hid_paths(hid, LOGITECH)? {
            let Some(device) = open(hid, &path, true) else {
                continue;
            };
            let caps = hid.caps(&device);
            // The HID++ long-report channel only.
            if caps.usage_page != 0xFF00 || caps.usage != 0x02 || caps.output_len != 20 {
                continue;
            }
            let product = hid.product(&device, PRODUCT_BYTES);
            let mut channel = hid.channel(device, usize::from(caps.input_len));
            // A cable or Bluetooth device answers as 0xFF; a receiver passes 1-6 on to its paired devices.
            if self.hidpp_battery(
                hid,
                &mut channel,
                0xFF,
                &format!("logitech:{pid}"),
                &product,
            )? {
                continue;
            }
            for slot in 1..=6u8 {
                let id = format!("logitech:{pid}:{slot}");
                self.hidpp_battery(hid, &mut channel, slot, &id, &product)?;
            }
        }
        Ok(())
    }

    // ---------- Pulsar (Compx receivers) ----------

    fn pulsar<H: Hid>(&mut self, hid: &mut H) -> Result<(), Abort> {
        for (pid, path) in hid_paths(hid, PULSAR)? {
            let Some(device) = open(hid, &path, true) else {
                continue;
            };
            let caps = hid.caps(&device);
            if caps.usage_page != 0xFF02 || caps.output_len != 17 {
                continue;
            }
            let product = hid.product(&device, PRODUCT_BYTES);
            let name = product.replace(" Receiver", "").replace(" Wireless", "");
            let id = format!("pulsar:{pid}");
            let mut channel = hid.channel(device, usize::from(caps.input_len));
            hid.write(&mut channel, &pulsar_request()).map_err(Abort)?;
            let end = hid.now_ms() + PULSAR_WAIT_MS;
            loop {
                let now = hid.now_ms();
                if now >= end {
                    break;
                }
                let Some(reply) = hid.read(&mut channel, wait_ms(end, now)) else {
                    break;
                };
                match pulsar_reply(&reply)? {
                    PulsarReply::Other => continue,
                    // Not a reply we understand.
                    PulsarReply::Unreadable => break,
                    PulsarReply::Battery { level, charging } => {
                        self.found(&id, Some(&name), i32::from(level), charging);
                        break;
                    }
                }
            }
            let answered = self
                .seen
                .iter()
                .any(|seen| seen.id == id && seen.level.is_some());
            if !answered {
                self.asleep(&id, Some(&name));
            }
        }
        Ok(())
    }

    // ---------- Bluetooth LE (what Windows already reads) ----------

    fn bluetooth<H: Hid>(&mut self, hid: &mut H) {
        for device in hid.bluetooth() {
            let name = device
                .name
                .as_deref()
                .map(|name| name.trim_end_matches('\0'));
            let id = format!("bt:{}", bluetooth_address(&device.instance_id));
            self.found(&id, name, i32::from(device.level), false);
        }
    }
}

/// The HID interfaces of one vendor, from the registry: "VID_1532&PID_00E8&MI_03" -> (product id, device path) for
/// each. Unplugged ones are listed too; they just fail to open.
fn hid_paths<H: Hid>(hid: &mut H, vendor: &str) -> Result<Vec<(String, String)>, Abort> {
    let mut list = Vec::new();
    let Some(devices) = hid.sub_keys(HID_KEY) else {
        return Ok(list);
    };
    let prefix = format!("VID_{vendor}&");
    for device in devices {
        let starts = device
            .get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(&prefix));
        if !starts {
            continue;
        }
        // The four characters after "VID_xxxx&PID_".
        let units: Vec<u16> = device.encode_utf16().collect();
        let Some(pid) = units.get(13..17) else {
            return Err(Abort(format!(
                "the registry key {device} is too short for a product id"
            )));
        };
        let pid: String = String::from_utf16_lossy(pid).chars().map(upper).collect();
        let Some(instances) = hid.sub_keys(&format!("{HID_KEY}\\{device}")) else {
            return Err(Abort(format!("the registry key {device} can't be read")));
        };
        for instance in instances {
            list.push((
                pid.clone(),
                format!(r"\\?\HID#{device}#{instance}#{HID_INTERFACE}"),
            ));
        }
    }
    Ok(list)
}

/// Opens a device for reading and writing. One that is only asked with feature reports (not `overlapped`) is
/// opened without any access when Windows keeps reading and writing to itself, as it does for mice and keyboards.
fn open<H: Hid>(hid: &mut H, path: &str, overlapped: bool) -> Option<H::Handle> {
    let flags = if overlapped { OVERLAPPED } else { 0 };
    let device = hid.create_file(path, READ_WRITE, SHARE_READ_WRITE, OPEN_EXISTING, flags);
    if device.is_none() && !overlapped {
        return hid.create_file(path, NO_ACCESS, SHARE_READ_WRITE, OPEN_EXISTING, 0);
    }
    device
}

/// One byte of a report. A report that is too short for it ends the look at this make of device, as the script's
/// exception does.
fn byte(report: &[u8], at: usize) -> Result<u8, Abort> {
    report.get(at).copied().ok_or_else(|| {
        Abort(format!(
            "a report of {} bytes is too short (byte {at} is read)",
            report.len()
        ))
    })
}

/// How long to wait for the next report when the waiting ends at `end`: what is left, and 1 ms at least.
fn wait_ms(end: u64, now: u64) -> u32 {
    end.saturating_sub(now).clamp(1, u64::from(u32::MAX)) as u32
}

// ---------- Razer's reports ----------

/// A Razer feature report: the report id and 90 bytes.
const RAZER_REPORT: usize = 91;
const RAZER_TRANSACTIONS: [u8; 3] = [0x1F, 0x3F, 0x9F];
/// The command class for power, and its two questions.
const RAZER_POWER: u8 = 0x07;
const RAZER_BATTERY: u8 = 0x80;
const RAZER_CHARGING: u8 = 0x84;
/// A device gets this long to make its answer.
const RAZER_SETTLE_MS: u32 = 60;

/// The question for a Razer device: report id 0, the transaction id, a data size of 2, the class and the command,
/// and the checksum over bytes 3 to 88.
fn razer_request(transaction: u8, class: u8, command: u8) -> [u8; RAZER_REPORT] {
    let mut report = [0u8; RAZER_REPORT];
    report[2] = transaction;
    report[6] = 2;
    report[7] = class;
    report[8] = command;
    report[89] = report[3..=88].iter().fold(0, |sum, byte| sum ^ byte);
    report
}

/// Whether a reply is to this question: the receiver understood it (it is a Razer control channel), even if the
/// mouse did not answer (status 4 while it is asleep).
fn razer_echoed(reply: &[u8; RAZER_REPORT], class: u8, command: u8) -> bool {
    reply[7] == class && reply[8] == command
}

/// Whether the device answered the question. Status 2 = answered.
fn razer_answered(reply: &[u8; RAZER_REPORT], class: u8, command: u8) -> bool {
    reply[1] == 0x02 && razer_echoed(reply, class, command)
}

/// A Razer battery level, 0-255, as a percentage.
fn razer_percent(raw: u8) -> i32 {
    (f64::from(u32::from(raw) * 100) / 255.0).round_ties_even() as i32
}

/// Asks a Razer device one question. The reply, or None. `echoed` is set when the receiver understood the question.
fn razer_ask<H: Hid>(
    hid: &mut H,
    device: &H::Handle,
    transaction: u8,
    class: u8,
    command: u8,
    echoed: &mut bool,
) -> Option<[u8; RAZER_REPORT]> {
    if !hid.set_feature(device, &razer_request(transaction, class, command)) {
        return None;
    }
    hid.sleep(RAZER_SETTLE_MS);
    let mut reply = [0u8; RAZER_REPORT];
    if !hid.get_feature(device, &mut reply) {
        return None;
    }
    if razer_echoed(&reply, class, command) {
        *echoed = true;
    }
    razer_answered(&reply, class, command).then_some(reply)
}

// ---------- Logitech's reports (HID++ 2.0) ----------

/// The report id of a HID++ long report, which is 20 bytes.
const HIDPP_LONG: u8 = 0x11;
const HIDPP_REPORT: usize = 20;
/// Tells our questions from those of other programs (Logitech's own software uses other numbers).
const SOFTWARE_ID: u8 = 0x0A;
/// A device gets this long to answer a question.
const HIDPP_WAIT_MS: u64 = 400;
// The features that are asked for. All of them only read.
const DEVICE_NAME: u16 = 0x0005;
const BATTERY_STATUS: u16 = 0x1000;
const BATTERY_VOLTAGE: u16 = 0x1001;
const UNIFIED_BATTERY: u16 = 0x1004;

/// A question for a HID++ device: the long report id, the device (0xFF, or a receiver's slot), the feature's index,
/// the function with our software id, and up to 16 bytes of arguments.
fn hidpp_request(device: u8, feature: u8, function: u8, arguments: &[u8]) -> [u8; HIDPP_REPORT] {
    let mut report = [0u8; HIDPP_REPORT];
    report[0] = HIDPP_LONG;
    report[1] = device;
    report[2] = feature;
    report[3] = (function << 4) | SOFTWARE_ID;
    for (to, argument) in report[4..].iter_mut().zip(arguments) {
        *to = *argument;
    }
    report
}

/// Asks a HID++ device one question and waits for its answer. None when it does not answer, or says it can't.
fn hidpp<H: Hid>(
    hid: &mut H,
    channel: &mut H::Channel,
    device: u8,
    feature: u8,
    function: u8,
    arguments: &[u8],
) -> Result<Option<Vec<u8>>, Abort> {
    let request = hidpp_request(device, feature, function, arguments);
    hid.write(channel, &request).map_err(Abort)?;
    let end = hid.now_ms() + HIDPP_WAIT_MS;
    loop {
        let now = hid.now_ms();
        if now >= end {
            return Ok(None);
        }
        let Some(reply) = hid.read(channel, wait_ms(end, now)) else {
            return Ok(None);
        };
        // Other reports come by on the same channel: other devices', and answers to other programs.
        if byte(&reply, 0)? != HIDPP_LONG || byte(&reply, 1)? != device {
            continue;
        }
        // HID++ 2.0 error.
        if byte(&reply, 2)? == 0xFF && byte(&reply, 3)? == feature {
            return Ok(None);
        }
        if byte(&reply, 2)? == feature && byte(&reply, 3)? == request[3] {
            return Ok(Some(reply));
        }
    }
}

/// Root: where is feature <id>? 0 when the device does not have it, or does not answer.
fn hidpp_feature<H: Hid>(
    hid: &mut H,
    channel: &mut H::Channel,
    device: u8,
    id: u16,
) -> Result<u8, Abort> {
    match hidpp(hid, channel, device, 0x00, 0, &id.to_be_bytes())? {
        Some(reply) => byte(&reply, 4),
        None => Ok(0),
    }
}

/// The device's own name, 16 characters a question. None when it has no name feature or does not say how long its
/// name is.
fn hidpp_name<H: Hid>(
    hid: &mut H,
    channel: &mut H::Channel,
    device: u8,
) -> Result<Option<String>, Abort> {
    let feature = hidpp_feature(hid, channel, device, DEVICE_NAME)?;
    if feature == 0 {
        return Ok(None);
    }
    let Some(reply) = hidpp(hid, channel, device, feature, 0, &[])? else {
        return Ok(None);
    };
    let len = usize::from(byte(&reply, 4)?);
    // One byte is one character, as the script reads them.
    let mut name: Vec<u8> = Vec::new();
    while name.len() < len {
        let Some(part) = hidpp(hid, channel, device, feature, 1, &[name.len() as u8])? else {
            break;
        };
        let before = name.len();
        let mut at = 4;
        while at < HIDPP_REPORT && name.len() < len {
            name.push(byte(&part, at)?);
            at += 1;
        }
        if name.len() == before {
            break;
        }
    }
    Ok(Some(name.into_iter().map(char::from).collect()))
}

/// What a battery feature's answer says: the level in percent, and whether it is charging.
type Reading = fn(&[u8]) -> Result<(i32, bool), Abort>;

/// Unified Battery, get_status.
fn unified_battery(reply: &[u8]) -> Result<(i32, bool), Abort> {
    let mut level = i32::from(byte(reply, 4)?);
    let coarse = byte(reply, 5)?;
    if level == 0 && coarse != 0 {
        // Only a coarse level: full, good, low or critical.
        level = if coarse & 8 != 0 {
            90
        } else if coarse & 4 != 0 {
            50
        } else if coarse & 2 != 0 {
            20
        } else {
            5
        };
    }
    let status = byte(reply, 6)?;
    Ok((level, status == 1 || status == 2))
}

/// Battery Status.
fn battery_status(reply: &[u8]) -> Result<(i32, bool), Abort> {
    let level = i32::from(byte(reply, 4)?);
    let status = byte(reply, 6)?;
    Ok((level, status == 1 || status == 2 || status == 4))
}

/// Battery Voltage.
fn battery_voltage(reply: &[u8]) -> Result<(i32, bool), Abort> {
    let millivolts = (i32::from(byte(reply, 4)?) << 8) | i32::from(byte(reply, 5)?);
    Ok((from_volts(millivolts), byte(reply, 6)? & 0x80 != 0))
}

/// A lithium-ion cell's voltage against how full it is: (millivolts, percent).
const LI_ION: [(i32, i32); 13] = [
    (4186, 100),
    (4067, 90),
    (3989, 80),
    (3922, 70),
    (3859, 60),
    (3811, 50),
    (3778, 40),
    (3751, 30),
    (3717, 20),
    (3671, 10),
    (3646, 5),
    (3579, 2),
    (3500, 0),
];

/// A battery's voltage as a percentage: on the straight line between the two steps it lies between.
fn from_volts(millivolts: i32) -> i32 {
    if millivolts >= LI_ION[0].0 {
        return 100;
    }
    for step in 1..LI_ION.len() {
        let (low, low_percent) = LI_ION[step];
        let (high, high_percent) = LI_ION[step - 1];
        if millivolts >= low {
            return low_percent + (millivolts - low) * (high_percent - low_percent) / (high - low);
        }
    }
    0
}

// ---------- Pulsar's reports ----------

const PULSAR_REPORT: usize = 17;
/// A receiver gets this long to answer.
const PULSAR_WAIT_MS: u64 = 600;

/// The question for a Pulsar receiver: report 0x08, command 0x04 (battery, which only reads), and the checksum
/// that makes the sum of all 17 bytes 0x55.
fn pulsar_request() -> [u8; PULSAR_REPORT] {
    let mut report = [0u8; PULSAR_REPORT];
    report[0] = 0x08;
    report[1] = 0x04;
    report[16] = pulsar_checksum(&report[..16]);
    report
}

fn pulsar_checksum(first_16: &[u8]) -> u8 {
    let sum: i32 = first_16.iter().map(|&byte| i32::from(byte)).sum();
    ((0x55 - sum) & 0xFF) as u8
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum PulsarReply {
    /// Not an answer to the battery question: the next report is read.
    Other,
    /// An answer, but not one we understand: nothing more is read.
    Unreadable,
    Battery {
        level: u8,
        charging: bool,
    },
}

fn pulsar_reply(reply: &[u8]) -> Result<PulsarReply, Abort> {
    if byte(reply, 0)? != 0x08 || byte(reply, 1)? != 0x04 {
        return Ok(PulsarReply::Other);
    }
    let mut first_16 = [0u8; 16];
    for (at, to) in first_16.iter_mut().enumerate() {
        *to = byte(reply, at)?;
    }
    if pulsar_checksum(&first_16) != byte(reply, 16)? || byte(reply, 6)? > 100 {
        return Ok(PulsarReply::Unreadable);
    }
    Ok(PulsarReply::Battery {
        level: byte(reply, 6)?,
        charging: byte(reply, 7)? == 1,
    })
}

// ---------- Bluetooth ----------

/// A Bluetooth device's address from its Windows device id: what follows the last "_", 12 characters at most, in
/// lower case.
fn bluetooth_address(instance_id: &str) -> String {
    let after = match instance_id.rfind('_') {
        Some(at) => &instance_id[at + 1..],
        None => instance_id,
    };
    let mut address = String::new();
    let mut units = 0;
    for c in after.chars() {
        units += c.len_utf16();
        if units > 12 {
            break;
        }
        address.push(lower(c));
    }
    address
}

// ---------- tests ----------
// No test touches a device. The PC here is the script's own record of one: testdata/deck-golden.txt has, for made-up
// mice, keyboards and receivers, every call battery.cs made and what it made of the answers (tools/deck-golden.ps1
// runs the script's own code to write it). A scan here has to make the same calls, with the same bytes, in the same
// order.

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const GOLDEN: &str = include_str!("../testdata/deck-golden.txt");

    /// Bytes as the golden file writes them: "=" and two hex digits each.
    fn hex(bytes: &[u8]) -> String {
        let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        format!("={digits}")
    }

    fn bytes(hex: &str) -> Vec<u8> {
        let digits = hex.strip_prefix('=').expect("bytes start with =");
        (0..digits.len() / 2)
            .map(|at| u8::from_str_radix(&digits[at * 2..at * 2 + 2], 16).unwrap())
            .collect()
    }

    /// Text as the golden file writes it: "=" and four hex digits for each UTF-16 code unit.
    fn text(hex: &str) -> String {
        let digits = hex.strip_prefix('=').expect("text starts with =");
        let units: Vec<u16> = (0..digits.len() / 4)
            .map(|at| u16::from_str_radix(&digits[at * 4..at * 4 + 4], 16).unwrap())
            .collect();
        String::from_utf16(&units).unwrap()
    }

    /// The lines of the golden file that start with this word, without it.
    fn golden(kind: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
        GOLDEN
            .lines()
            .filter_map(move |line| line.strip_prefix(kind)?.strip_prefix(' '))
            .map(|rest| rest.split(' ').collect())
    }

    fn number(hex: &str) -> u8 {
        u8::from_str_radix(hex, 16).unwrap()
    }

    // ---------- the three questions ----------

    #[test]
    fn the_razer_question_is_these_91_bytes() {
        let mut battery = [0u8; 91];
        battery[2] = 0x1F;
        battery[6] = 0x02;
        battery[7] = 0x07;
        battery[8] = 0x80;
        battery[89] = 0x02 ^ 0x07 ^ 0x80;
        assert_eq!(razer_request(0x1F, 0x07, 0x80), battery);
        let mut charging = [0u8; 91];
        charging[2] = 0x9F;
        charging[6] = 0x02;
        charging[7] = 0x07;
        charging[8] = 0x84;
        charging[89] = 0x81;
        assert_eq!(razer_request(0x9F, 0x07, 0x84), charging);
        // Only these are asked: the battery level and whether it is charging, with the three transaction ids.
        assert_eq!(RAZER_TRANSACTIONS, [0x1F, 0x3F, 0x9F]);
        assert_eq!(
            (RAZER_POWER, RAZER_BATTERY, RAZER_CHARGING),
            (0x07, 0x80, 0x84)
        );
    }

    #[test]
    fn the_razer_question_is_the_scripts_byte_for_byte() {
        let mut cases = 0;
        for case in golden("razer-request") {
            let asked = razer_request(number(case[0]), number(case[1]), number(case[2]));
            assert_eq!(hex(&asked), case[3], "{case:?}");
            cases += 1;
        }
        assert_eq!(cases, 100);
    }

    #[test]
    fn the_hidpp_question_is_these_20_bytes() {
        // Root, function 0: where is feature 0x1004? The 0x0A is our software id.
        let mut root = [0u8; 20];
        root[..6].copy_from_slice(&[0x11, 0xFF, 0x00, 0x0A, 0x10, 0x04]);
        assert_eq!(hidpp_request(0xFF, 0x00, 0, &[0x10, 0x04]), root);
        // Function 1 of the feature at index 6, to the device in a receiver's slot 2.
        let mut status = [0u8; 20];
        status[..4].copy_from_slice(&[0x11, 0x02, 0x06, 0x1A]);
        assert_eq!(hidpp_request(0x02, 0x06, 1, &[]), status);
        // Arguments past the report's end are left out.
        assert_eq!(hidpp_request(1, 2, 0, &[0xEE; 40])[4..], [0xEE; 16]);
        // The features that are asked for, all of which only tell.
        assert_eq!(
            (
                DEVICE_NAME,
                BATTERY_STATUS,
                BATTERY_VOLTAGE,
                UNIFIED_BATTERY
            ),
            (0x0005, 0x1000, 0x1001, 0x1004)
        );
    }

    #[test]
    fn the_hidpp_question_is_the_scripts_byte_for_byte() {
        let mut cases = 0;
        for case in golden("hidpp-request") {
            let asked = hidpp_request(
                number(case[0]),
                number(case[1]),
                number(case[2]),
                &bytes(case[3]),
            );
            assert_eq!(hex(&asked), case[4], "{case:?}");
            cases += 1;
        }
        assert_eq!(cases, 288);
    }

    #[test]
    fn the_pulsar_question_is_these_17_bytes() {
        let mut battery = [0u8; 17];
        battery[0] = 0x08;
        battery[1] = 0x04;
        battery[16] = 0x49;
        assert_eq!(pulsar_request(), battery);
        // All 17 bytes add up to 0x55.
        let sum: u32 = pulsar_request().iter().map(|&byte| u32::from(byte)).sum();
        assert_eq!(sum & 0xFF, 0x55);
    }

    // ---------- the answers ----------

    #[test]
    fn a_razer_battery_byte_becomes_the_scripts_level() {
        let mut cases = 0;
        for case in golden("razer-level") {
            let level = razer_percent(number(case[0])).clamp(0, 100);
            assert_eq!(level.to_string(), case[1], "{case:?}");
            cases += 1;
        }
        assert_eq!(cases, 256);
        assert_eq!(razer_percent(0), 0);
        assert_eq!(razer_percent(255), 100);
    }

    #[test]
    fn a_razer_reply_counts_when_it_repeats_the_question_and_says_it_is_answered() {
        let reply = |status: u8, class: u8, command: u8| {
            let mut reply = [0u8; 91];
            reply[1] = status;
            reply[7] = class;
            reply[8] = command;
            reply
        };
        assert!(razer_answered(&reply(2, 0x07, 0x80), 0x07, 0x80));
        // Status 4: the receiver understood, the mouse did not answer.
        assert!(!razer_answered(&reply(4, 0x07, 0x80), 0x07, 0x80));
        assert!(razer_echoed(&reply(4, 0x07, 0x80), 0x07, 0x80));
        // An answer to another question, or none at all.
        assert!(!razer_echoed(&reply(2, 0x07, 0x84), 0x07, 0x80));
        assert!(!razer_echoed(&[0u8; 91], 0x07, 0x80));
    }

    #[test]
    fn a_voltage_becomes_the_scripts_percentage() {
        let mut cases = 0;
        for case in golden("volts") {
            let millivolts: i32 = case[0].parse().unwrap();
            assert_eq!(from_volts(millivolts).to_string(), case[1], "{case:?}");
            cases += 1;
        }
        assert_eq!(cases, 733);
        assert_eq!(from_volts(4186), 100);
        assert_eq!(from_volts(3811), 50);
        assert_eq!(from_volts(3500), 0);
        assert_eq!(from_volts(3499), 0);
    }

    #[test]
    fn a_battery_features_answer_is_read_as_the_script_reads_it() {
        let mut cases = 0;
        for case in golden("hidpp-battery") {
            let read: Reading = match case[0] {
                "1004" => unified_battery,
                "1000" => battery_status,
                "1001" => battery_voltage,
                other => panic!("an unknown battery feature: {other}"),
            };
            let mut reply = [0u8; 20];
            reply[..4].copy_from_slice(&[0x11, 0xFF, 0x07, 0x0A]);
            reply[4..7].copy_from_slice(&bytes(case[1]));
            let (level, charging) = read(&reply).unwrap();
            let said = format!("{} {}", level.clamp(0, 100), u8::from(charging));
            assert_eq!(said, format!("{} {}", case[2], case[3]), "{case:?}");
            cases += 1;
        }
        assert_eq!(cases, 596);
    }

    #[test]
    fn a_pulsar_report_is_read_as_the_script_reads_it() {
        let mut cases = 0;
        for case in golden("pulsar-reply") {
            let said = match pulsar_reply(&bytes(case[0])).unwrap() {
                PulsarReply::Other => "other".to_string(),
                PulsarReply::Unreadable => "unreadable".to_string(),
                PulsarReply::Battery { level, charging } => {
                    format!("{level} {}", u8::from(charging))
                }
            };
            assert_eq!(said, case[1..].join(" "), "{case:?}");
            cases += 1;
        }
        assert_eq!(cases, 402);
    }

    #[test]
    fn a_report_that_is_too_short_ends_the_look_at_that_make() {
        assert!(pulsar_reply(&[0x08]).is_err());
        assert!(pulsar_reply(&[0x08, 0x04, 0, 0, 0, 0, 50, 0]).is_err());
        // Not an answer at all: it is passed over before its length matters.
        assert_eq!(pulsar_reply(&[0x09, 0x04]), Ok(PulsarReply::Other));
        assert!(unified_battery(&[0x11, 0xFF, 7, 0x1A, 50, 0]).is_err());
        assert!(battery_status(&[0x11, 0xFF, 7, 0x0A]).is_err());
        assert!(battery_voltage(&[]).is_err());
        assert_eq!(
            byte(&[1, 2], 2),
            Err(Abort(
                "a report of 2 bytes is too short (byte 2 is read)".into()
            ))
        );
    }

    #[test]
    fn a_bluetooth_address_is_what_follows_the_last_underscore() {
        assert_eq!(
            bluetooth_address(r"BTHLE\DEV_C2B3F1A4D5E6\7&1ED4D4A7&0&C2B3F1A4D5E6"),
            "c2b3f1a4d5e6"
        );
        // 12 characters at most; all of the id when it has no "_".
        assert_eq!(bluetooth_address("X_0123456789ABCDEF"), "0123456789ab");
        assert_eq!(bluetooth_address(r"BTHLE\NOUNDERSCORE"), r"bthle\nounde");
        assert_eq!(bluetooth_address("DEV_"), "");
        assert_eq!(bluetooth_address(""), "");
    }

    // ---------- whole scans, against the script's record ----------

    /// A PC that answers as the script's record of a scan says, and fails the test when it is asked anything but
    /// what the script asked at that point.
    struct Recorded {
        scan: &'static str,
        record: VecDeque<&'static str>,
        /// The path each device was opened with, by its handle (which counts from 1).
        opened: Vec<String>,
        /// How many reports were written to devices.
        written: usize,
    }

    impl Recorded {
        /// The next line of the record, which has to start with `asked`: what follows it.
        fn answer(&mut self, asked: &str) -> &'static str {
            let scan = self.scan;
            let Some(line) = self.record.pop_front() else {
                panic!("{scan}: asked {asked:?}, where the script asked nothing more");
            };
            line.strip_prefix(asked)
                .unwrap_or_else(|| panic!("{scan}: asked {asked:?}, where the script did: {line}"))
        }

        /// The device path of an open handle, in capitals.
        fn path(&self, handle: usize) -> String {
            self.opened[handle - 1].to_uppercase()
        }
    }

    impl Hid for Recorded {
        type Handle = usize;
        type Channel = (usize, usize);

        fn sub_keys(&mut self, key: &str) -> Option<Vec<String>> {
            let answer = self.answer(&format!("keys {key} "));
            if answer == "!" {
                return None;
            }
            let mut words = answer.split(' ');
            let count: usize = words.next().unwrap().parse().unwrap();
            let names: Vec<String> = words.map(str::to_string).collect();
            assert_eq!(names.len(), count, "{}: {answer}", self.scan);
            Some(names)
        }

        fn create_file(
            &mut self,
            path: &str,
            access: u32,
            share: u32,
            disposition: u32,
            flags: u32,
        ) -> Option<usize> {
            let asked = format!("open {path} {access:x} {share} {disposition} {flags:x} ");
            let handle: usize = self.answer(&asked).parse().ok()?;
            self.opened.push(path.to_string());
            assert_eq!(
                handle,
                self.opened.len(),
                "{}: handles count from 1",
                self.scan
            );
            Some(handle)
        }

        fn set_feature(&mut self, device: &usize, report: &[u8]) -> bool {
            // Only a Razer device is ever written a feature report, and only Razer's own 91 bytes.
            assert!(self.path(*device).contains("#VID_1532&"), "{}", self.scan);
            assert_eq!(report.len(), 91);
            self.written += 1;
            self.answer(&format!("setfeature {device} {} ", hex(report))) == "1"
        }

        fn get_feature(&mut self, device: &usize, report: &mut [u8]) -> bool {
            let answer = self.answer(&format!("getfeature {device} {} ", hex(report)));
            if answer == "!" {
                return false;
            }
            report.copy_from_slice(&bytes(answer));
            true
        }

        fn product(&mut self, device: &usize, room: u32) -> String {
            match self.answer(&format!("product {device} {room} ")) {
                "!" => String::new(),
                name => text(name),
            }
        }

        fn caps(&mut self, device: &usize) -> Caps {
            let answer = self.answer(&format!("caps {device} "));
            if answer == "!" {
                return Caps::default();
            }
            let n: Vec<&str> = answer.split(' ').collect();
            Caps {
                usage: u16::from_str_radix(n[0], 16).unwrap(),
                usage_page: u16::from_str_radix(n[1], 16).unwrap(),
                input_len: n[2].parse().unwrap(),
                output_len: n[3].parse().unwrap(),
                feature_len: n[4].parse().unwrap(),
            }
        }

        fn sleep(&mut self, ms: u32) {
            assert_eq!(self.answer(&format!("sleep {ms}")), "", "{}", self.scan);
        }

        /// The clock stands still: a wait only ends when the record says that no report came.
        fn now_ms(&mut self) -> u64 {
            0
        }

        fn channel(&mut self, device: usize, input_len: usize) -> (usize, usize) {
            let asked = format!("channel {device} {input_len}");
            assert_eq!(self.answer(&asked), "", "{}", self.scan);
            (device, input_len)
        }

        fn write(&mut self, channel: &mut (usize, usize), report: &[u8]) -> Result<(), String> {
            // Only a Logitech device is ever written a HID++ long report, and only a Pulsar device Pulsar's
            // one question.
            let path = self.path(channel.0);
            if path.contains("#VID_046D&") {
                assert_eq!(
                    (report.len(), report[0], report[3] & 0x0F),
                    (20, 0x11, 0x0A)
                );
            } else {
                assert!(path.contains("#VID_3554&"), "{}: {path}", self.scan);
                assert_eq!(report, pulsar_request());
            }
            self.written += 1;
            let (device, _) = *channel;
            match self.answer(&format!("write {device} {} ", hex(report))) {
                "1" => Ok(()),
                _ => Err("the device did not take the report".into()),
            }
        }

        fn read(&mut self, channel: &mut (usize, usize), timeout_ms: u32) -> Option<Vec<u8>> {
            // With the clock standing still, all of the time is left: 400 ms for Logitech, 600 for Pulsar.
            let is_logitech = self.path(channel.0).contains("#VID_046D&");
            assert_eq!(timeout_ms, if is_logitech { 400 } else { 600 });
            let (device, input_len) = *channel;
            match self.answer(&format!("read {device} ")) {
                "-" => None,
                report => {
                    let report = bytes(report);
                    assert_eq!(report.len(), input_len, "{}", self.scan);
                    Some(report)
                }
            }
        }

        fn bluetooth(&mut self) -> Vec<BluetoothDevice> {
            // "BTHLE" and 6 (present | all classes) are in hid.rs, which has its own test for them.
            let Ok(count) = self.answer("bluetooth BTHLE 6 ").parse::<usize>() else {
                return Vec::new();
            };
            (0..count)
                .map(|_| {
                    let device: Vec<&str> = self.answer("btdevice ").split(' ').collect();
                    BluetoothDevice {
                        level: device[0].parse().unwrap(),
                        name: (device[1] != "!").then(|| text(device[1])),
                        instance_id: text(device[2]),
                    }
                })
                .collect()
        }
    }

    #[test]
    fn every_golden_scan_asks_the_devices_what_the_script_asks_and_gives_the_scripts_line() {
        let mut lines = GOLDEN.lines();
        let mut scanner = Scanner::new();
        let (mut scans, mut written, mut forgotten) = (0, 0, 0);
        while let Some(line) = lines.next() {
            if line == "forget" {
                scanner = Scanner::new();
                forgotten += 1;
            }
            let Some(scan) = line.strip_prefix("scan ") else {
                continue;
            };
            let mut record = VecDeque::new();
            let result = loop {
                let line = lines.next().expect("a scan ends with its result");
                match line.strip_prefix("result [") {
                    Some(result) => break result.strip_suffix(']').unwrap(),
                    None => record.push_back(line),
                }
            };
            let mut pc = Recorded {
                scan,
                record,
                opened: Vec::new(),
                written: 0,
            };
            let said = scanner.scan(&mut pc, &mut |_why| {});
            assert_eq!(pc.record.front(), None, "{scan}: the script went on");
            assert_eq!(said.replace('\0', "\u{2400}"), result, "{scan}");
            scans += 1;
            written += pc.written;
        }
        // All of the file was there to be compared.
        assert_eq!((scans, forgotten), (58, 36));
        assert_eq!(written, 209 + 118);
    }

    // ---------- what is remembered ----------

    #[test]
    fn a_device_that_stops_answering_stays_listed_without_a_level() {
        let mut scanner = Scanner::new();
        assert_eq!(scanner.line(), "bats ");
        scanner.found("razer:00A6", Some("  Razer Viper "), 80, true);
        scanner.found("pulsar:F58A", Some("Pulsar X2"), 45, false);
        assert_eq!(
            scanner.line(),
            "bats razer:00A6|80|1|Razer Viper;pulsar:F58A|45|0|Pulsar X2"
        );
        // The next scan: only the second one answers. The first keeps its place, its name and its charger.
        scanner.start();
        scanner.found("pulsar:F58A", Some("Pulsar X2"), 44, false);
        assert_eq!(
            scanner.line(),
            "bats razer:00A6|-|1|Razer Viper;pulsar:F58A|44|0|Pulsar X2"
        );
        // It answers again.
        scanner.start();
        scanner.found("razer:00A6", Some("Razer Viper"), 79, false);
        assert_eq!(
            scanner.line(),
            "bats razer:00A6|79|0|Razer Viper;pulsar:F58A|-|0|Pulsar X2"
        );
    }

    #[test]
    fn a_device_is_known_by_its_first_name_until_it_tells_another() {
        let mut scanner = Scanner::new();
        // A receiver whose mouse is asleep: known from now on, without a level.
        scanner.asleep("razer:00A6", Some("Razer Receiver"));
        assert_eq!(scanner.line(), "bats razer:00A6|-|0|Razer Receiver");
        // Being asleep again does not rename it; answering does.
        scanner.asleep("razer:00A6", Some("Another Name"));
        assert_eq!(scanner.line(), "bats razer:00A6|-|0|Razer Receiver");
        scanner.found("razer:00A6", Some("Razer Viper"), 50, false);
        assert_eq!(scanner.line(), "bats razer:00A6|50|0|Razer Viper");
        // No name, or an empty one, leaves the name as it is.
        scanner.found("razer:00A6", None, 51, false);
        scanner.found("razer:00A6", Some(""), 52, false);
        assert_eq!(scanner.line(), "bats razer:00A6|52|0|Razer Viper");
    }

    #[test]
    fn a_device_without_a_name_goes_by_its_id() {
        let mut scanner = Scanner::new();
        scanner.found("bt:c2b3f1a4d5e6", None, 61, false);
        scanner.asleep("logitech:C547:2", Some(""));
        assert_eq!(
            scanner.line(),
            "bats bt:c2b3f1a4d5e6|61|0|bt:c2b3f1a4d5e6;logitech:C547:2|-|0|logitech:C547:2"
        );
    }

    #[test]
    fn a_level_is_kept_between_0_and_100() {
        let mut scanner = Scanner::new();
        scanner.found("a", None, 200, false);
        scanner.found("b", None, -5, false);
        scanner.found("c", None, 100, false);
        assert_eq!(scanner.line(), "bats a|100|0|a;b|0|0|b;c|100|0|c");
    }

    #[test]
    fn a_name_cannot_break_the_line() {
        let mut scanner = Scanner::new();
        scanner.found("a", Some("Keys|To;Go"), 50, false);
        // A line break in a name would end the line for deck.js. The script does not think of it.
        scanner.found("b", Some("Two\r\nLines"), 50, false);
        assert_eq!(scanner.line(), "bats a|50|0|Keys To Go;b|50|0|Two  Lines");
    }

    // ---------- giving up on a device ----------

    /// A PC with one receiver that takes every question and only ever sends one report that answers nothing, every
    /// `every` milliseconds.
    struct Chatty {
        vendor: &'static str,
        caps: Caps,
        now: u64,
        every: u64,
        report: Vec<u8>,
        /// How long each read was willing to wait.
        waits: Vec<u32>,
        written: Vec<Vec<u8>>,
    }

    impl Hid for Chatty {
        type Handle = ();
        type Channel = ();

        fn sub_keys(&mut self, key: &str) -> Option<Vec<String>> {
            Some(vec![match key {
                HID_KEY => format!("VID_{}&PID_C0DE&MI_01", self.vendor),
                _ => "1".to_string(),
            }])
        }

        fn create_file(&mut self, _: &str, _: u32, _: u32, _: u32, _: u32) -> Option<()> {
            Some(())
        }

        fn set_feature(&mut self, _: &(), _: &[u8]) -> bool {
            false
        }

        fn get_feature(&mut self, _: &(), _: &mut [u8]) -> bool {
            false
        }

        fn product(&mut self, _: &(), _: u32) -> String {
            "Chatty Wireless Receiver".into()
        }

        fn caps(&mut self, _: &()) -> Caps {
            self.caps
        }

        fn sleep(&mut self, ms: u32) {
            self.now += u64::from(ms);
        }

        fn now_ms(&mut self) -> u64 {
            self.now
        }

        fn channel(&mut self, _: (), _: usize) {}

        fn write(&mut self, _: &mut (), report: &[u8]) -> Result<(), String> {
            self.written.push(report.to_vec());
            Ok(())
        }

        fn read(&mut self, _: &mut (), timeout_ms: u32) -> Option<Vec<u8>> {
            self.waits.push(timeout_ms);
            if self.every > u64::from(timeout_ms) {
                self.now += u64::from(timeout_ms);
                return None;
            }
            self.now += self.every;
            Some(self.report.clone())
        }

        fn bluetooth(&mut self) -> Vec<BluetoothDevice> {
            Vec::new()
        }
    }

    fn chatty(vendor: &'static str, caps: Caps, every: u64, report: &[u8]) -> Chatty {
        Chatty {
            vendor,
            caps,
            now: 1000,
            every,
            report: report.to_vec(),
            waits: Vec::new(),
            written: Vec::new(),
        }
    }

    const HIDPP_CHANNEL: Caps = Caps {
        usage: 0x02,
        usage_page: 0xFF00,
        input_len: 20,
        output_len: 20,
        feature_len: 0,
    };

    #[test]
    fn a_logitech_device_gets_400_ms_to_answer_however_much_else_comes_by() {
        // Another device's report every 150 ms.
        let other = hidpp_request(0x03, 0x00, 0, &[]);
        let mut pc = chatty(LOGITECH, HIDPP_CHANNEL, 150, &other);
        assert_eq!(
            hidpp(&mut pc, &mut (), 0x01, 0x00, 0, &[0x10, 0x04]),
            Ok(None)
        );
        assert_eq!(pc.waits, [400, 250, 100]);
        assert_eq!(pc.now, 1400);
        // Every 100 ms: the fourth report comes as the time is up, and no fifth is waited for.
        let mut pc = chatty(LOGITECH, HIDPP_CHANNEL, 100, &other);
        assert_eq!(
            hidpp(&mut pc, &mut (), 0x01, 0x00, 0, &[0x10, 0x04]),
            Ok(None)
        );
        assert_eq!(pc.waits, [400, 300, 200, 100]);
        // Nothing at all: one wait of 400 ms.
        let mut pc = chatty(LOGITECH, HIDPP_CHANNEL, u64::MAX, &other);
        assert_eq!(
            hidpp(&mut pc, &mut (), 0x01, 0x00, 0, &[0x10, 0x04]),
            Ok(None)
        );
        assert_eq!(pc.waits, [400]);
    }

    #[test]
    fn a_receiver_with_nothing_paired_is_asked_21_questions_and_nothing_else() {
        // As 0xFF and as each of the six slots, where each of the three battery features is.
        let mut pc = chatty(LOGITECH, HIDPP_CHANNEL, u64::MAX, &[]);
        let mut scanner = Scanner::new();
        assert_eq!(scanner.scan(&mut pc, &mut |why| panic!("{why}")), "bats ");
        let mut asked = Vec::new();
        for device in [0xFF, 1, 2, 3, 4, 5, 6] {
            for feature in [[0x10, 0x04], [0x10, 0x00], [0x10, 0x01]] {
                asked.push(hidpp_request(device, 0x00, 0, &feature).to_vec());
            }
        }
        assert_eq!(pc.written, asked);
        // 21 questions of 400 ms each, and nothing waited for besides.
        assert_eq!(pc.now, 1000 + 21 * 400);
    }

    #[test]
    fn a_pulsar_receiver_gets_600_ms_to_answer() {
        let caps = Caps {
            usage: 0x02,
            usage_page: 0xFF02,
            input_len: 17,
            output_len: 17,
            feature_len: 0,
        };
        // A report about something else every 250 ms.
        let mut other = [0u8; 17];
        other[..2].copy_from_slice(&[0x08, 0x05]);
        let mut pc = chatty(PULSAR, caps, 250, &other);
        let mut scanner = Scanner::new();
        // It is there, so it is listed, without a level. " Wireless" and " Receiver" are not part of the name.
        assert_eq!(
            scanner.scan(&mut pc, &mut |why| panic!("{why}")),
            "bats pulsar:C0DE|-|0|Chatty"
        );
        assert_eq!(pc.waits, [600, 350, 100]);
        assert_eq!(pc.written, [pulsar_request().to_vec()]);
    }

    #[test]
    fn an_interface_that_is_not_the_vendor_channel_is_written_nothing() {
        let keyboard = Caps {
            usage: 0x06,
            usage_page: 0x01,
            input_len: 9,
            output_len: 2,
            feature_len: 0,
        };
        for vendor in [LOGITECH, PULSAR] {
            // The right usage page with reports of another length is not it either.
            for caps in [
                keyboard,
                Caps::default(),
                Caps {
                    output_len: 64,
                    ..HIDPP_CHANNEL
                },
                Caps {
                    usage: 0x01,
                    output_len: 7,
                    ..HIDPP_CHANNEL
                },
                // The right usage page and the right length, with another usage: not the long-report channel.
                Caps {
                    usage: 0x01,
                    ..HIDPP_CHANNEL
                },
                Caps {
                    usage: 0x04,
                    ..HIDPP_CHANNEL
                },
                Caps {
                    usage_page: 0xFF02,
                    output_len: 16,
                    ..HIDPP_CHANNEL
                },
            ] {
                let mut pc = chatty(vendor, caps, u64::MAX, &[]);
                assert_eq!(
                    Scanner::new().scan(&mut pc, &mut |why| panic!("{why}")),
                    "bats "
                );
                assert_eq!(pc.written, [] as [Vec<u8>; 0], "{vendor} {caps:?}");
            }
        }
        // Another make of device is not even opened: nothing is asked of it.
        let mut pc = chatty("045E", HIDPP_CHANNEL, u64::MAX, &[]);
        assert_eq!(
            Scanner::new().scan(&mut pc, &mut |why| panic!("{why}")),
            "bats "
        );
        assert_eq!((pc.written.len(), pc.waits.len()), (0, 0));
    }

    /// A PC with one Razer mouse that has three interfaces, as most have. The mouse answers on those in `answering`
    /// and is silent on the others.
    #[derive(Default)]
    struct ThreeInterfaces {
        answering: Vec<&'static str>,
        /// The path each device was opened with, by its handle.
        opened: Vec<String>,
        /// The interface each question went to, in order.
        asked: Vec<&'static str>,
        /// The last question, and whether its interface answers.
        last: Option<([u8; RAZER_REPORT], bool)>,
    }

    const INTERFACES: [&str; 3] = ["MI_00", "MI_01", "MI_02"];

    impl Hid for ThreeInterfaces {
        type Handle = usize;
        type Channel = ();

        fn sub_keys(&mut self, key: &str) -> Option<Vec<String>> {
            Some(match key {
                HID_KEY => INTERFACES
                    .iter()
                    .map(|interface| format!("VID_1532&PID_00A6&{interface}"))
                    .collect(),
                _ => vec!["7&1".to_string()],
            })
        }

        fn create_file(&mut self, path: &str, _: u32, _: u32, _: u32, _: u32) -> Option<usize> {
            self.opened.push(path.to_string());
            Some(self.opened.len() - 1)
        }

        fn set_feature(&mut self, device: &usize, report: &[u8]) -> bool {
            let interface = INTERFACES
                .into_iter()
                .find(|interface| self.opened[*device].contains(interface))
                .expect("one of the three");
            self.asked.push(interface);
            let question = report.try_into().expect("a Razer report");
            self.last = Some((question, self.answering.contains(&interface)));
            true
        }

        fn get_feature(&mut self, _: &usize, report: &mut [u8]) -> bool {
            let Some((question, true)) = self.last.take() else {
                return false;
            };
            // The question comes back as answered (status 2), with half a battery.
            report.copy_from_slice(&question);
            report[1] = 0x02;
            report[10] = 0x80;
            true
        }

        fn product(&mut self, _: &usize, _: u32) -> String {
            "Razer Viper".into()
        }

        fn caps(&mut self, _: &usize) -> Caps {
            Caps::default()
        }

        fn sleep(&mut self, _: u32) {}

        fn now_ms(&mut self) -> u64 {
            0
        }

        fn channel(&mut self, _: usize, _: usize) {}

        fn write(&mut self, _: &mut (), _: &[u8]) -> Result<(), String> {
            panic!("a Razer device is only asked with feature reports");
        }

        fn read(&mut self, _: &mut (), _: u32) -> Option<Vec<u8>> {
            panic!("a Razer device is only asked with feature reports");
        }

        fn bluetooth(&mut self) -> Vec<BluetoothDevice> {
            Vec::new()
        }
    }

    #[test]
    fn a_razer_mouse_is_asked_on_one_interface_once_it_is_known_and_on_none_twice_in_a_scan() {
        let mut scanner = Scanner::new();
        let mut scan = |answering: &[&'static str]| {
            let mut pc = ThreeInterfaces {
                answering: answering.to_vec(),
                ..Default::default()
            };
            let line = scanner.scan(&mut pc, &mut |why| panic!("{why}"));
            (line, pc.asked)
        };
        let level = "bats razer:00A6|50|0|Razer Viper";
        let asleep = "bats razer:00A6|-|0|Razer Viper";
        // The first scan goes through the interfaces until one answers: three transaction ids on the first, which
        // is silent, then the battery and the charger on the second. The third is not asked at all.
        let (line, asked) = scan(&["MI_01"]);
        assert_eq!(line, level);
        assert_eq!(asked, ["MI_00", "MI_00", "MI_00", "MI_01", "MI_01"]);
        // From then on the one that answered is asked, and alone.
        let (line, asked) = scan(&["MI_01"]);
        assert_eq!(line, level);
        assert_eq!(asked, ["MI_01", "MI_01"]);
        // The mouse is gone: the known interface is asked first, then the others, and the known one not again.
        let (line, asked) = scan(&[]);
        assert_eq!(line, asleep);
        assert_eq!(
            asked,
            ["MI_01", "MI_01", "MI_01", "MI_00", "MI_00", "MI_00", "MI_02", "MI_02", "MI_02"]
        );
        // It is back on another interface, which is the known one from then on.
        let (line, asked) = scan(&["MI_02"]);
        assert_eq!(line, level);
        assert_eq!(
            asked,
            ["MI_01", "MI_01", "MI_01", "MI_00", "MI_00", "MI_00", "MI_02", "MI_02"]
        );
        let (line, asked) = scan(&["MI_00", "MI_01", "MI_02"]);
        assert_eq!(line, level);
        assert_eq!(asked, ["MI_02", "MI_02"]);
    }

    #[test]
    fn what_ends_the_look_at_a_make_of_device_is_told() {
        // Reports of 3 bytes, where byte 4 is read.
        let short = Caps {
            input_len: 3,
            ..HIDPP_CHANNEL
        };
        let mut pc = chatty(LOGITECH, short, 10, &[0x11, 0xFF, 0x00]);
        let mut told = Vec::new();
        Scanner::new().scan(&mut pc, &mut |why| told.push(why));
        assert_eq!(
            told,
            ["Logitech batteries: a report of 3 bytes is too short (byte 3 is read)"]
        );
    }
}
