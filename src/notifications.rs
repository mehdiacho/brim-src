//! Mirrored toast notifications, polled every 3 s on their own MTA thread like Nusa.
//!
//! `UserNotificationListener.NotificationChanged` only fires for packaged apps, so an unpackaged
//! build has to poll. The first poll only records what is already in Action Center; later polls
//! hand each new toast (app, title, body) to the UI thread. Without notification access every
//! poll fails quickly and the thread keeps trying, which is what Nusa does too.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{Error, Result};

use crate::app::WM_NOTIFICATION;
use crate::util::{log, post};

const POLL: Duration = Duration::from_secs(3);

#[derive(Clone, Debug)]
pub struct Toast {
    pub app: String,
    pub title: String,
    pub body: String,
}

/// Toasts waiting for the UI thread, oldest first.
pub static QUEUE: Mutex<Vec<Toast>> = Mutex::new(Vec::new());

pub fn spawn() {
    let _ = std::thread::Builder::new().name("notifications".into()).spawn(|| {
        crate::util::log_thread("notifications");
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let mut seen: Option<HashSet<u32>> = None;
        let mut last_error = None;
        let mut asked = false;
        loop {
            match poll(&mut seen, &mut asked) {
                Ok(()) => last_error = None,
                Err(e) => {
                    let code = e.code();
                    if last_error != Some(code) {
                        log(format!("notifications: {e}"));
                        last_error = Some(code);
                    }
                }
            }
            std::thread::sleep(POLL);
        }
    });
}

fn poll(seen: &mut Option<HashSet<u32>>, asked: &mut bool) -> Result<()> {
    let listener = UserNotificationListener::Current()?;
    let mut status = listener.GetAccessStatus()?;
    if status == UserNotificationListenerAccessStatus::Unspecified && !*asked {
        *asked = true;
        status = listener.RequestAccessAsync()?.join()?;
    }
    if status != UserNotificationListenerAccessStatus::Allowed {
        return Err(Error::from(E_ACCESSDENIED));
    }
    let list = listener.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    if seen.is_none() {
        log(format!("notifications: access allowed, {} in Action Center", list.Size()?));
    }
    let mut now = HashSet::new();
    let mut fresh = Vec::new();
    for i in 0..list.Size()? {
        let n = list.GetAt(i)?;
        let id = n.Id()?;
        now.insert(id);
        if seen.as_ref().is_some_and(|s| !s.contains(&id)) {
            if let Ok(t) = toast(&n) {
                if !t.app.to_ascii_lowercase().starts_with("brim") {
                    fresh.push(t);
                }
            }
        }
    }
    *seen = Some(now);
    if !fresh.is_empty() {
        QUEUE.lock().unwrap().extend(fresh);
        post(WM_NOTIFICATION);
    }
    Ok(())
}

fn toast(n: &UserNotification) -> Result<Toast> {
    let app = n.AppInfo()?.DisplayInfo()?.DisplayName()?.to_string_lossy();
    let binding = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
    let texts = binding.GetTextElements()?;
    let text = |i: u32| texts.GetAt(i).and_then(|t| t.Text()).map(|s| s.to_string_lossy()).unwrap_or_default();
    let count = texts.Size()?;
    Ok(Toast { app, title: text(0), body: if count > 1 { text(1) } else { String::new() } })
}
