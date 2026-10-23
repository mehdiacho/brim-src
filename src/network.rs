//! Network status from `Windows.Networking.Connectivity.NetworkInformation`.
//!
//! `NetworkStatusChanged` fires on a thread-pool thread, often several times per change, so it
//! only posts `WM_NETWORK`; the window debounces that and reads the status itself.

use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler};

use crate::app::WM_NETWORK;
use crate::util::{log, post};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Link {
    Wifi,
    Ethernet,
    Cellular,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Net {
    Offline,
    /// Connected, but without internet access. The string is the SSID or link name.
    Limited(Link, String),
    Online(Link, String),
}

pub fn watch() {
    let handler = NetworkStatusChangedEventHandler::new(|_| {
        post(WM_NETWORK);
        Ok(())
    });
    if let Err(e) = NetworkInformation::NetworkStatusChanged(&handler) {
        log(format!("network watch: {e}"));
    }
}

pub fn status() -> Net {
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return Net::Offline };
    let level = profile.GetNetworkConnectivityLevel().unwrap_or(NetworkConnectivityLevel::None);
    let (link, name) = if profile.IsWlanConnectionProfile().unwrap_or(false) {
        let ssid = profile.WlanConnectionProfileDetails().and_then(|d| d.GetConnectedSsid()).map(|s| s.to_string_lossy());
        (Link::Wifi, ssid.unwrap_or_else(|_| "Wi-Fi".into()))
    } else if profile.IsWwanConnectionProfile().unwrap_or(false) {
        (Link::Cellular, "Cellular".into())
    } else {
        (Link::Ethernet, "Ethernet".into())
    };
    match level {
        NetworkConnectivityLevel::InternetAccess => Net::Online(link, name),
        NetworkConnectivityLevel::None => Net::Offline,
        _ => Net::Limited(link, name),
    }
}
