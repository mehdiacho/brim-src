//! Battery, charger and display-brightness changes, all delivered to the window as
//! `WM_POWERBROADCAST` (Nusa registers only the brightness power setting; battery and charger come
//! from `PBT_APMPOWERSTATUSCHANGE`, which every top-level window receives).

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Power::{GetSystemPowerStatus, POWERBROADCAST_SETTING, RegisterPowerSettingNotification, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemServices::GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS;
use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE;

pub const LOW: u8 = 20;
pub const CRITICAL: u8 = 10;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Battery {
    pub ac: bool,
    pub percent: u8,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Alert {
    Plugged,
    Unplugged,
    Low,
    Critical,
    Full,
}

pub fn register(hwnd: HWND) {
    unsafe {
        let _ = RegisterPowerSettingNotification(HANDLE(hwnd.0), &GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS, DEVICE_NOTIFY_WINDOW_HANDLE);
    }
}

/// None on machines without a battery.
pub fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    if s.BatteryFlag == 128 || s.BatteryFlag == 255 || s.BatteryLifePercent > 100 {
        return None;
    }
    Some(Battery { ac: s.ACLineStatus == 1, percent: s.BatteryLifePercent })
}

/// What, if anything, is worth telling the user about the change from `prev` to `now`.
pub fn alert(prev: Battery, now: Battery) -> Option<Alert> {
    if prev.ac != now.ac {
        return Some(if now.ac { Alert::Plugged } else { Alert::Unplugged });
    }
    if now.ac {
        return (prev.percent < 100 && now.percent == 100).then_some(Alert::Full);
    }
    if prev.percent > CRITICAL && now.percent <= CRITICAL {
        Some(Alert::Critical)
    } else if prev.percent > LOW && now.percent <= LOW {
        Some(Alert::Low)
    } else {
        None
    }
}

/// The brightness percentage carried by a `PBT_POWERSETTINGCHANGE`, if it is the one registered.
pub unsafe fn brightness(setting: *const POWERBROADCAST_SETTING) -> Option<u32> {
    let s = unsafe { setting.as_ref()? };
    if s.PowerSetting != GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS || s.DataLength < 4 {
        return None;
    }
    Some(unsafe { std::ptr::read_unaligned(s.Data.as_ptr() as *const u32) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(ac: bool, percent: u8) -> Battery {
        Battery { ac, percent }
    }

    #[test]
    fn alerts() {
        assert_eq!(alert(b(false, 50), b(true, 50)), Some(Alert::Plugged));
        assert_eq!(alert(b(true, 50), b(false, 50)), Some(Alert::Unplugged));
        assert_eq!(alert(b(false, 21), b(false, 20)), Some(Alert::Low));
        assert_eq!(alert(b(false, 20), b(false, 19)), None);
        assert_eq!(alert(b(false, 11), b(false, 10)), Some(Alert::Critical));
        assert_eq!(alert(b(true, 99), b(true, 100)), Some(Alert::Full));
        assert_eq!(alert(b(true, 100), b(true, 100)), None);
    }
}
