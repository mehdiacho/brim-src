//! Battery detail: the charge, how long it has left or how long until it's full, and how fast
//! it's charging or draining. Windows' own estimate gives the time left; the battery report
//! (`Windows.Devices.Power`) gives the rate and the capacities for the time to full.

use windows::Devices::Power::Battery as Report;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

use super::{Face, Module, bright, dim};

/// One reading.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Reading {
    pub percent: u8,
    pub ac: bool,
    /// Windows' estimate of the seconds left on battery.
    pub left: Option<u32>,
    /// Milliwatts, more than 0 while charging and less while draining.
    pub rate: Option<i32>,
    /// Milliwatt-hours in it now, and when full.
    pub now: Option<i32>,
    pub full: Option<i32>,
}

#[derive(Default)]
pub struct Battery {
    face: Option<Face>,
}

fn read() -> Option<Reading> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    if s.BatteryFlag == 128 || s.BatteryFlag == 255 || s.BatteryLifePercent > 100 {
        return None;
    }
    let report = Report::AggregateBattery().and_then(|b| b.GetReport()).ok();
    let num = |f: fn(&windows::Devices::Power::BatteryReport) -> windows::core::Result<windows::Foundation::IReference<i32>>| report.as_ref().and_then(|r| f(r).ok()?.Value().ok());
    Some(Reading {
        percent: s.BatteryLifePercent,
        ac: s.ACLineStatus == 1,
        left: (s.BatteryLifeTime != u32::MAX).then_some(s.BatteryLifeTime),
        rate: num(|r| r.ChargeRateInMilliwatts()),
        now: num(|r| r.RemainingCapacityInMilliwattHours()),
        full: num(|r| r.FullChargeCapacityInMilliwattHours()),
    })
}

/// `3h 12m`, `40m`, `<1m`.
pub fn span_text(secs: u32) -> String {
    let m = secs / 60;
    match (m / 60, m % 60) {
        (0, 0) => "<1m".into(),
        (0, m) => format!("{m}m"),
        (h, m) => format!("{h}h {m:02}m"),
    }
}

/// What the bar shows for a reading, or for no battery at all.
pub fn battery_face(r: Option<Reading>) -> Face {
    let Some(r) = r else { return vec![dim("No battery")] };
    let mut face = vec![bright(format!("{}%", r.percent))];
    let watts = r.rate.filter(|&w| w.abs() >= 500).map(|w| dim(format!("{}W", (w.abs() as f64 / 1000.0).round())));
    let charging = r.ac && r.rate.is_some_and(|w| w > 0) && r.percent < 100;
    if charging {
        // Time to full from what's still missing and the rate it's coming in at.
        let to_full = match (r.now, r.full, r.rate) {
            (Some(now), Some(full), Some(w)) if full > now && w > 0 => Some(((full - now) as f64 / w as f64 * 3600.0) as u32),
            _ => None,
        };
        match to_full {
            Some(s) => face.extend([bright(span_text(s)), dim("to full")]),
            None => face.push(dim("Charging")),
        }
    } else if r.ac {
        face.push(dim(if r.percent >= 100 { "Full" } else { "Plugged in" }));
        return face;
    } else {
        let left = r.left.or(match (r.now, r.rate) {
            (Some(now), Some(w)) if w < 0 => Some((now as f64 / -w as f64 * 3600.0) as u32),
            _ => None,
        });
        match left {
            Some(s) => face.extend([bright(span_text(s)), dim("left")]),
            None => face.push(dim("On battery")),
        }
    }
    face.extend(watts);
    face
}

impl Module for Battery {
    fn poll(&mut self) -> bool {
        let face = battery_face(read());
        let changed = self.face.as_ref() != Some(&face);
        self.face = Some(face);
        changed
    }

    fn face(&self) -> Face {
        self.face.clone().unwrap_or_else(|| vec![dim("Battery")])
    }

    fn room(&self) -> Face {
        vec![bright("100%"), bright("88h 88m"), dim("to full"), dim("88W")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(f: Face) -> String {
        f.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn spans_read_short() {
        assert_eq!([span_text(30), span_text(40 * 60 + 5), span_text(3 * 3600 + 12 * 60)], ["<1m", "40m", "3h 12m"]);
    }

    #[test]
    fn faces_for_each_state() {
        let r = Reading { percent: 82, ..Default::default() };
        assert_eq!(text(battery_face(None)), "No battery");
        // Draining, with Windows' estimate and the rate.
        assert_eq!(text(battery_face(Some(Reading { left: Some(3 * 3600 + 12 * 60), rate: Some(-8_400), ..r }))), "82% 3h 12m left 8W");
        // No estimate yet: worked out from the capacity.
        assert_eq!(text(battery_face(Some(Reading { now: Some(20_000), rate: Some(-10_000), ..r }))), "82% 2h 00m left 10W");
        assert_eq!(text(battery_face(Some(r))), "82% On battery");
        // Charging: 10 Wh to go at 15 W is 40 minutes.
        assert_eq!(text(battery_face(Some(Reading { ac: true, rate: Some(15_000), now: Some(40_000), full: Some(50_000), ..r }))), "82% 40m to full 15W");
        assert_eq!(text(battery_face(Some(Reading { ac: true, rate: Some(15_000), ..r }))), "82% Charging 15W");
        assert_eq!(text(battery_face(Some(Reading { ac: true, rate: Some(0), ..r }))), "82% Plugged in");
        assert_eq!(text(battery_face(Some(Reading { ac: true, percent: 100, ..r }))), "100% Full");
    }
}
