//! A stand-in toast activator for testing Brim's replies: started by COM as a local server, it
//! writes the arguments and user input it receives to probe.log beside itself, then exits.
#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::io::Write;
use std::sync::mpsc::{Sender, channel};
use std::sync::Mutex;
use std::time::Duration;

use windows::Win32::System::Com::*;
use windows::Win32::UI::Notifications::*;
use windows::core::*;

pub const CLSID: GUID = GUID::from_u128(0x6d1f3c2a_8b4e_4f7a_9c3d_2e5b7a9f1c40);
static DONE: Mutex<Option<Sender<()>>> = Mutex::new(None);

#[implement(INotificationActivationCallback)]
struct Probe;

impl INotificationActivationCallback_Impl for Probe_Impl {
    fn Activate(&self, aumid: &PCWSTR, args: &PCWSTR, data: *const NOTIFICATION_USER_INPUT_DATA, count: u32) -> Result<()> {
        let mut out = String::new();
        unsafe {
            out += &format!("aumid={}\nargs={}\n", aumid.to_string().unwrap_or_default(), args.to_string().unwrap_or_default());
            for d in std::slice::from_raw_parts(data, count as usize) {
                out += &format!("input {}={}\n", d.Key.to_string().unwrap_or_default(), d.Value.to_string().unwrap_or_default());
            }
        }
        let log = std::env::current_exe().unwrap().with_file_name("probe.log");
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log).unwrap();
        let _ = f.write_all(out.as_bytes());
        if let Some(tx) = DONE.lock().unwrap().as_ref() {
            let _ = tx.send(());
        }
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, _outer: Ref<IUnknown>, iid: *const GUID, obj: *mut *mut c_void) -> Result<()> {
        let unk: IUnknown = Probe.into();
        unsafe { unk.query(iid, obj).ok() }
    }
    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

fn main() -> Result<()> {
    let log = std::env::current_exe().unwrap().with_file_name("probe.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = writeln!(f, "started {:?}", std::env::args().skip(1).collect::<Vec<_>>());
    }
    let (tx, rx) = channel();
    *DONE.lock().unwrap() = Some(tx);
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let factory: IClassFactory = Factory.into();
        let cookie = CoRegisterClassObject(&CLSID, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE);
        let log = std::env::current_exe().unwrap().with_file_name("probe.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(log) {
            let _ = writeln!(f, "registered {:?}", cookie.as_ref().map_err(|e| e.message()));
        }
        let cookie = cookie?;
        let _ = rx.recv_timeout(Duration::from_secs(60));
        // Let the call return to the caller before going.
        std::thread::sleep(Duration::from_millis(300));
        let _ = CoRevokeClassObject(cookie);
    }
    Ok(())
}
