//! Bluetooth connect/disconnect on its own MTA thread.
//!
//! Mirrors Nusa: `ConnectionStatusChanged` events from the paired devices land in a channel that
//! the thread drains every 500 ms. After a connect the device battery is re-read at 1.5, 2.5 and
//! 4 s, because headsets publish it a moment after they connect. The battery level comes from the
//! BTHENUM devnode's battery property through cfgmgr32.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Foundation::TypedEventHandler;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::DEVPROPTYPE;
use windows::Win32::Foundation::DEVPROPKEY;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{GUID, IInspectable, PCWSTR, Result, w};

use crate::app::WM_BLUETOOTH;
use crate::util::{log, post};

const BATTERY_RETRY_MS: [u64; 3] = [1500, 2500, 4000];
const DEVPKEY_BLUETOOTH_BATTERY: DEVPROPKEY =
    DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 2 };

#[derive(Clone, Debug)]
pub struct Event {
    pub name: String,
    pub connected: bool,
    pub battery: Option<u8>,
}

/// Events waiting for the UI thread, oldest first.
pub static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());

pub fn spawn() {
    let _ = std::thread::Builder::new().name("bluetooth".into()).spawn(|| {
        crate::util::log_thread("bluetooth");
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        if let Err(e) = run() {
            log(format!("bluetooth thread: {e}"));
        }
    });
}

fn run() -> Result<()> {
    let (tx, rx) = mpsc::channel::<(u64, bool)>();
    let selector = BluetoothDevice::GetDeviceSelectorFromPairingState(true)?;
    let infos = DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()?;
    let mut names = HashMap::new();
    // The devices own the event registrations, so they live as long as the thread.
    let mut devices = Vec::new();
    for i in 0..infos.Size()? {
        let Ok(dev) = infos.GetAt(i).and_then(|info| BluetoothDevice::FromIdAsync(&info.Id()?)?.join()) else { continue };
        let addr = dev.BluetoothAddress()?;
        let tx = tx.clone();
        dev.ConnectionStatusChanged(&TypedEventHandler::<BluetoothDevice, IInspectable>::new(move |d, _| {
            let connected = d.ok()?.ConnectionStatus()? == BluetoothConnectionStatus::Connected;
            let _ = tx.send((addr, connected));
            Ok(())
        }))?;
        names.insert(addr, dev.Name()?.to_string_lossy());
        devices.push(dev);
    }
    log(format!("bluetooth: watching {} paired devices", devices.len()));

    // (address, connected at, next retry index) for connects whose battery isn't known yet.
    let mut pending: Vec<(u64, Instant, usize)> = Vec::new();
    loop {
        // Sleep until a device connects or disconnects, or the next battery retry is due.
        let due = pending.iter().map(|(_, since, next)| (*since + Duration::from_millis(BATTERY_RETRY_MS[*next])).saturating_duration_since(Instant::now())).min();
        let first = match due {
            Some(d) => rx.recv_timeout(d).ok(),
            None => Some(rx.recv().map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_ABORT))?),
        };
        for (addr, connected) in first.into_iter().chain(rx.try_iter()) {
            pending.retain(|p| p.0 != addr);
            let battery = if connected { battery(addr) } else { None };
            if connected && battery.is_none() {
                pending.push((addr, Instant::now(), 0));
            }
            let name = names.get(&addr).cloned().unwrap_or_default();
            push(Event { name, connected, battery });
        }
        pending.retain_mut(|(addr, since, next)| {
            if since.elapsed() < Duration::from_millis(BATTERY_RETRY_MS[*next]) {
                return true;
            }
            *next += 1;
            if let Some(level) = battery(*addr) {
                let name = names.get(addr).cloned().unwrap_or_default();
                push(Event { name, connected: true, battery: Some(level) });
                return false;
            }
            *next < BATTERY_RETRY_MS.len()
        });
    }
}

fn push(e: Event) {
    EVENTS.lock().unwrap().push(e);
    post(WM_BLUETOOTH);
}

/// Battery percentage from the first present BTHENUM devnode whose instance ID carries `addr`.
fn battery(addr: u64) -> Option<u8> {
    let needle: Vec<u16> = format!("{addr:012X}").encode_utf16().collect();
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    unsafe {
        let mut len = 0u32;
        if CM_Get_Device_ID_List_SizeW(&mut len, w!("BTHENUM"), flags) != CR_SUCCESS || len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_ID_ListW(w!("BTHENUM"), &mut buf, flags) != CR_SUCCESS {
            return None;
        }
        for id in buf.split(|&c| c == 0).filter(|s| s.windows(needle.len()).any(|w| w == needle)) {
            let mut id = id.to_vec();
            id.push(0);
            let mut node = 0u32;
            if CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                continue;
            }
            let (mut ty, mut level, mut size) = (DEVPROPTYPE(0), 0u8, 1u32);
            let cr = CM_Get_DevNode_PropertyW(node, &DEVPKEY_BLUETOOTH_BATTERY, &mut ty, Some(&mut level), &mut size, 0);
            if cr == CR_SUCCESS && level <= 100 {
                return Some(level);
            }
        }
    }
    None
}
