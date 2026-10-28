//! The modules that fetch from the network: the calendar's next event, from an iCal (.ics) link,
//! and the weather, from Open-Meteo (no key). Each fetch runs on a throwaway thread, like the
//! lyrics, and leaves its result in the module's inbox for the next once-a-second poll.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Data::Json::JsonObject;
use windows::Foundation::Uri;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HSTRING, PCWSTR, PWSTR, h, w};

use crate::modules::{Face, Module, Prefs, bright, dim, glyph};
use crate::util::{from_wide, log};

const USER_AGENT: &str = "Brim/0.1 (Windows notch; mehdiacho.tech/brim)";
const CALENDAR_EVERY: Duration = Duration::from_secs(15 * 60);
const WEATHER_EVERY: Duration = Duration::from_secs(30 * 60);
/// After a failed fetch, try again this much sooner.
const RETRY: Duration = Duration::from_secs(2 * 60);
/// How far ahead the calendar looks, in minutes.
const AHEAD: i64 = 7 * 24 * 60;
/// Longest event name the bar shows, in characters.
const MAX_TITLE: usize = 22;

/// A fetch's result, left for the next poll to pick up.
type Inbox<T> = Arc<Mutex<Option<Result<T, String>>>>;

/// Run `job` on a throwaway thread with WinRT started, leaving what it returns in `inbox`.
fn fetch_in<T: Send + 'static>(name: &str, inbox: &Inbox<T>, job: impl FnOnce() -> Result<T, String> + Send + 'static) {
    let inbox = inbox.clone();
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let got = job();
        *inbox.lock().unwrap() = Some(got);
    });
}

/// A GET of `url` as text. WinHTTP rather than WinRT's `HttpClient`: that one refuses servers on
/// Let's Encrypt's newest certificates (Open-Meteo's, for one) with a secure-channel failure that
/// curl and .NET don't hit.
fn get(url: &str) -> Result<String, String> {
    get_bytes(url, usize::MAX).map(|body| String::from_utf8_lossy(&body).into_owned())
}

/// A GET of `url`, refused once the body passes `limit` bytes.
pub fn get_bytes(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let wide: Vec<u16> = url.encode_utf16().collect();
    let mut parts = URL_COMPONENTS { dwStructSize: size_of::<URL_COMPONENTS>() as u32, dwHostNameLength: u32::MAX, dwUrlPathLength: u32::MAX, dwExtraInfoLength: u32::MAX, ..Default::default() };
    unsafe { WinHttpCrackUrl(&wide, 0, &mut parts) }.map_err(|e| failure(&e))?;
    let piece = |p: PWSTR, n: u32| if p.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.0, n as usize) }) };
    let host = HSTRING::from(piece(parts.lpszHostName, parts.dwHostNameLength));
    let path = HSTRING::from(piece(parts.lpszUrlPath, parts.dwUrlPathLength) + &piece(parts.lpszExtraInfo, parts.dwExtraInfoLength));
    let secure = if parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
    // Each handle is closed however the fetch ends.
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                let _ = unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let open = |h: *mut core::ffi::c_void| if h.is_null() { Err(failure(&windows::core::Error::from_thread())) } else { Ok(Handle(h)) };
    unsafe {
        let session = open(WinHttpOpen(&HSTRING::from(USER_AGENT), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 20_000);
        let connect = open(WinHttpConnect(session.0, &host, parts.nPort, 0))?;
        let request = open(WinHttpOpenRequest(connect.0, w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), secure))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|e| failure(&e))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| failure(&e))?;
        let (mut status, mut len) = (0u32, size_of::<u32>() as u32);
        let _ = WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as _), &mut len, std::ptr::null_mut());
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }
        let mut body = Vec::new();
        loop {
            let mut ready = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut ready).map_err(|e| failure(&e))?;
            if ready == 0 {
                break;
            }
            if body.len() + ready as usize > limit {
                return Err("Too big".into());
            }
            let at = body.len();
            body.resize(at + ready as usize, 0u8);
            let mut read = 0u32;
            WinHttpReadData(request.0, body[at..].as_mut_ptr() as _, ready, &mut read).map_err(|e| failure(&e))?;
            body.truncate(at + read as usize);
        }
        Ok(body)
    }
}

/// A Windows error as text, its code when it carries no message.
fn failure(e: &windows::core::Error) -> String {
    let message = e.message();
    if message.is_empty() { format!("Error {:#010x}", e.code().0) } else { message }
}

fn escape(s: &str) -> String {
    Uri::EscapeComponent(&HSTRING::from(s)).map_or_else(|_| String::new(), |s| s.to_string_lossy())
}

/// Minutes since 1970-01-01 00:00, local time.
pub type Min = i64;

/// Days since 1970-01-01 of a calendar date.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The calendar date `z` days after 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

/// Monday is 0.
fn weekday(day: i64) -> u32 {
    (day + 3).rem_euclid(7) as u32
}

fn days_in_month(y: i64, m: u32) -> u32 {
    let next = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
    (next - days_from_civil(y, m, 1)) as u32
}

fn systemtime(t: Min) -> SYSTEMTIME {
    let (y, m, d) = civil_from_days(t.div_euclid(1440));
    let min = t.rem_euclid(1440);
    SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, wDayOfWeek: ((weekday(t.div_euclid(1440)) + 1) % 7) as u16, wHour: (min / 60) as u16, wMinute: (min % 60) as u16, wSecond: 0, wMilliseconds: 0 }
}

fn from_systemtime(s: &SYSTEMTIME) -> Min {
    days_from_civil(s.wYear as i64, s.wMonth as u32, s.wDay as u32) * 1440 + s.wHour as i64 * 60 + s.wMinute as i64
}

pub fn local_now() -> Min {
    from_systemtime(&unsafe { windows::Win32::System::SystemInformation::GetLocalTime() })
}

/// A UTC time in this PC's time zone, with daylight saving as it is on that date.
fn utc_to_local(t: Min) -> Min {
    let mut local = SYSTEMTIME::default();
    match unsafe { SystemTimeToTzSpecificLocalTime(None, &systemtime(t), &mut local) } {
        Ok(()) => from_systemtime(&local),
        Err(_) => t,
    }
}

/// `t` as the clock in the taskbar writes times, and as a short weekday.
fn time_text(t: Min) -> String {
    let mut buf = [0u16; 32];
    unsafe { GetTimeFormatEx(None, TIME_NOSECONDS, Some(&systemtime(t)), None, Some(&mut buf)) };
    from_wide(&buf)
}

fn weekday_text(t: Min) -> String {
    let mut buf = [0u16; 16];
    unsafe { GetDateFormatEx(None, ENUM_DATE_FORMATS_FLAGS(0), Some(&systemtime(t)), w!("ddd"), Some(&mut buf), None) };
    from_wide(&buf)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, PartialEq, Debug)]
struct Rule {
    freq: Freq,
    interval: i64,
    count: Option<u32>,
    until: Option<Min>,
    /// (which one in the month, 0 for every; weekday, Monday 0).
    byday: Vec<(i32, u32)>,
    bymonthday: Vec<i32>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Event {
    uid: String,
    pub summary: String,
    pub start: Min,
    /// Length in minutes.
    pub len: i64,
    all_day: bool,
    rule: Option<Rule>,
    exdates: Vec<Min>,
    /// For a moved occurrence of a recurring event: the start it replaces.
    recurrence_id: Option<Min>,
    cancelled: bool,
}

/// An iCal date or date-time: (local minutes, whether it's a whole day).
fn parse_time(value: &str, to_local: &dyn Fn(Min) -> Min) -> Option<(Min, bool)> {
    let v = value.trim();
    let num = |a: usize, b: usize| v.get(a..b)?.parse::<u32>().ok();
    let day = days_from_civil(num(0, 4)? as i64, num(4, 6)?, num(6, 8)?);
    if v.len() == 8 {
        return Some((day * 1440, true));
    }
    if v.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let t = day * 1440 + num(9, 11)? as i64 * 60 + num(11, 13)? as i64;
    // Times with a TZID are read as local: most calendars are kept in the zone they're used in.
    Some((if v.ends_with('Z') { to_local(t) } else { t }, false))
}

/// An iCal DURATION (`PT1H30M`, `P1D`), in minutes.
fn parse_duration(v: &str) -> Option<i64> {
    let (neg, v) = v.strip_prefix('-').map_or((false, v), |v| (true, v));
    let v = v.trim_start_matches('+').strip_prefix('P')?;
    let (mut total, mut n) = (0i64, 0i64);
    for c in v.chars() {
        match c {
            '0'..='9' => n = n * 10 + c.to_digit(10)? as i64,
            'W' => (total, n) = (total + n * 7 * 1440, 0),
            'D' => (total, n) = (total + n * 1440, 0),
            'H' => (total, n) = (total + n * 60, 0),
            'M' => (total, n) = (total + n, 0),
            'S' => n = 0,
            'T' => {}
            _ => return None,
        }
    }
    Some(if neg { -total } else { total })
}

fn parse_rule(v: &str, to_local: &dyn Fn(Min) -> Min) -> Option<Rule> {
    let mut rule = Rule { freq: Freq::Daily, interval: 1, count: None, until: None, byday: Vec::new(), bymonthday: Vec::new() };
    let mut freq = None;
    for part in v.split(';') {
        let Some((k, val)) = part.split_once('=') else { continue };
        match k {
            "FREQ" => {
                freq = match val {
                    "DAILY" => Some(Freq::Daily),
                    "WEEKLY" => Some(Freq::Weekly),
                    "MONTHLY" => Some(Freq::Monthly),
                    "YEARLY" => Some(Freq::Yearly),
                    // Hourly and finer don't make a calendar's next-up.
                    _ => return None,
                }
            }
            "INTERVAL" => rule.interval = val.parse::<i64>().ok().filter(|n| *n > 0)?,
            "COUNT" => rule.count = val.parse().ok(),
            "UNTIL" => rule.until = parse_time(val, to_local).map(|(t, day)| if day { t + 1439 } else { t }),
            "BYDAY" => {
                for d in val.split(',') {
                    let at = d.len().checked_sub(2)?;
                    let wd = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|w| *w == &d[at..])? as u32;
                    let n = if at == 0 { 0 } else { d[..at].trim_start_matches('+').parse().ok()? };
                    rule.byday.push((n, wd));
                }
            }
            "BYMONTHDAY" => rule.bymonthday = val.split(',').filter_map(|d| d.parse().ok()).collect(),
            _ => {}
        }
    }
    rule.freq = freq?;
    Some(rule)
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push(' '),
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

/// The events in an iCal file. `to_local` turns UTC times into local ones.
pub fn parse_ics(text: &str, to_local: &dyn Fn(Min) -> Min) -> Vec<Event> {
    // Lines that start with a space or tab carry on the one before.
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        match (raw.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => lines.push(raw.to_string()),
        }
    }
    let mut events = Vec::new();
    let mut ev: Option<Event> = None;
    let mut end: Option<Min> = None;
    let mut duration: Option<i64> = None;
    for line in &lines {
        let Some((head, value)) = line.split_once(':') else { continue };
        let name = head.split(';').next().unwrap_or("").to_ascii_uppercase();
        match (name.as_str(), ev.as_mut()) {
            ("BEGIN", None) if value == "VEVENT" => {
                ev = Some(Event::default());
                (end, duration) = (None, None);
            }
            ("END", Some(_)) if value == "VEVENT" => {
                let mut e = ev.take().unwrap();
                e.len = match (end, duration) {
                    (Some(t), _) => (t - e.start).max(0),
                    (None, Some(d)) => d.max(0),
                    (None, None) if e.all_day => 1440,
                    _ => 0,
                };
                events.push(e);
            }
            ("UID", Some(e)) => e.uid = value.to_string(),
            ("SUMMARY", Some(e)) => e.summary = unescape(value).trim().to_string(),
            ("DTSTART", Some(e)) => {
                if let Some((t, day)) = parse_time(value, to_local) {
                    (e.start, e.all_day) = (t, day);
                }
            }
            ("DTEND", Some(_)) => end = parse_time(value, to_local).map(|t| t.0),
            ("DURATION", Some(_)) => duration = parse_duration(value),
            ("RRULE", Some(e)) => e.rule = parse_rule(value, to_local),
            ("EXDATE", Some(e)) => e.exdates.extend(value.split(',').filter_map(|v| parse_time(v, to_local).map(|t| t.0))),
            ("RECURRENCE-ID", Some(e)) => e.recurrence_id = parse_time(value, to_local).map(|t| t.0),
            ("STATUS", Some(e)) => e.cancelled = value.eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    events
}

/// Whether a recurring event's rule puts an occurrence on `day` (an occurrence on its first day
/// is assumed).
fn on_day(rule: &Rule, first: i64, day: i64) -> bool {
    let (sy, sm, sd) = civil_from_days(first);
    let (y, m, d) = civil_from_days(day);
    match rule.freq {
        Freq::Daily => (day - first) % rule.interval == 0,
        Freq::Weekly => {
            let monday = |x: i64| x - weekday(x) as i64;
            let weeks = (monday(day) - monday(first)) / 7;
            let wd = weekday(day);
            weeks % rule.interval == 0 && if rule.byday.is_empty() { wd == weekday(first) } else { rule.byday.iter().any(|b| b.1 == wd) }
        }
        Freq::Monthly => {
            let months = (y * 12 + m as i64) - (sy * 12 + sm as i64);
            if months % rule.interval != 0 {
                return false;
            }
            let last = days_in_month(y, m);
            if !rule.byday.is_empty() {
                let wd = weekday(day);
                let (nth, from_end) = ((d as i32 - 1) / 7 + 1, -((last as i32 - d as i32) / 7 + 1));
                rule.byday.iter().any(|&(n, w)| w == wd && (n == 0 || n == nth || n == from_end))
            } else if !rule.bymonthday.is_empty() {
                rule.bymonthday.iter().any(|&md| md == d as i32 || (md < 0 && last as i32 + md + 1 == d as i32))
            } else {
                d == sd
            }
        }
        Freq::Yearly => (y - sy) % rule.interval == 0 && m == sm && d == sd,
    }
}

/// Starts of `e` that overlap [from, to).
fn occurrences(e: &Event, from: Min, to: Min) -> Vec<Min> {
    let Some(rule) = &e.rule else {
        return if e.start < to && e.start + e.len.max(1) > from { vec![e.start] } else { Vec::new() };
    };
    let (first, tod) = (e.start.div_euclid(1440), e.start.rem_euclid(1440));
    let last_day = to.div_euclid(1440).min(rule.until.map_or(i64::MAX, |u| u.div_euclid(1440)));
    let mut out = Vec::new();
    let mut count = 0;
    // Day by day from the first: plain and dependable, and only run every quarter of an hour.
    for day in first..=last_day.min(first + 40 * 366) {
        if !on_day(rule, first, day) {
            continue;
        }
        let t = day * 1440 + tod;
        if rule.until.is_some_and(|u| t > u) {
            break;
        }
        count += 1;
        if rule.count.is_some_and(|c| count > c) {
            break;
        }
        if t < to && t + e.len.max(1) > from && !e.exdates.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// The event on now, or else the next one within a week: (start, length, name).
pub fn next_up(events: &[Event], now: Min) -> Option<(Min, i64, String)> {
    let moved: Vec<(&str, Min)> = events.iter().filter_map(|e| Some((e.uid.as_str(), e.recurrence_id?))).collect();
    let mut best: Option<(Min, i64, &str)> = None;
    for e in events.iter().filter(|e| !e.all_day && !e.cancelled) {
        for t in occurrences(e, now, now + AHEAD) {
            // An occurrence moved elsewhere is shown where it went (its own event).
            if e.rule.is_some() && moved.contains(&(e.uid.as_str(), t)) {
                continue;
            }
            let on = t <= now;
            let better = match best {
                None => true,
                // Something on now beats anything later; among those, the one that began last.
                Some((bt, _, _)) => (on && (bt > now || t > bt)) || (!on && bt > now && t < bt),
            };
            if better {
                best = Some((t, e.len, e.summary.as_str()));
            }
        }
    }
    best.map(|(t, len, s)| (t, len, s.to_string()))
}

fn short(s: &str) -> String {
    if s.chars().count() <= MAX_TITLE {
        return s.to_string();
    }
    s.chars().take(MAX_TITLE - 1).collect::<String>().trim_end().to_string() + "\u{2026}"
}

/// What the calendar shows for `next` at `now`: when, then what.
fn calendar_face(next: Option<&(Min, i64, String)>, now: Min) -> Face {
    let cal = glyph("\u{E787}");
    let Some((t, _, name)) = next else { return vec![cal, dim("Nothing this week")] };
    let name = if name.is_empty() { "Busy".to_string() } else { short(name) };
    let when = if *t <= now {
        "Now".to_string()
    } else if t - now < 60 {
        format!("in {}m", t - now)
    } else if t.div_euclid(1440) == now.div_euclid(1440) {
        time_text(*t)
    } else {
        format!("{} {}", weekday_text(*t), time_text(*t))
    };
    vec![cal, dim(when), bright(name)]
}

/// The next event from an iCal link, refetched every quarter of an hour.
pub struct Calendar {
    url: String,
    events: Vec<Event>,
    next: Option<(Min, i64, String)>,
    shown: Face,
    due: Instant,
    inbox: Inbox<Vec<Event>>,
    error: Option<String>,
}

impl Calendar {
    pub fn load(prefs: &Prefs) -> Self {
        let url = prefs.get("mod.calendar.url").cloned().unwrap_or_default();
        Self { url, events: Vec::new(), next: None, shown: Vec::new(), due: Instant::now(), inbox: Inbox::default(), error: None }
    }
}

impl Module for Calendar {
    fn poll(&mut self) -> bool {
        let now = Instant::now();
        if !self.url.is_empty() && now >= self.due {
            self.due = now + CALENDAR_EVERY;
            // webcal:// is the same address over https.
            let url = self.url.replacen("webcal://", "https://", 1);
            fetch_in("calendar", &self.inbox, move || get(&url).map(|text| parse_ics(&text, &utc_to_local)));
        }
        if let Some(got) = self.inbox.lock().unwrap().take() {
            match got {
                Ok(events) => {
                    log(format!("calendar: {} events", events.len()));
                    (self.events, self.error) = (events, None);
                }
                Err(e) => {
                    // The link is a secret, so only the error is logged.
                    log(format!("calendar: {e}"));
                    self.error = Some("Couldn't read the calendar".into());
                    self.due = now + RETRY;
                }
            }
        }
        let t = local_now();
        self.next = next_up(&self.events, t);
        let face = self.face_at(t);
        if face == self.shown {
            return false;
        }
        self.shown = face;
        true
    }

    fn face(&self) -> Face {
        if self.shown.is_empty() { self.face_at(local_now()) } else { self.shown.clone() }
    }

    fn save(&self, prefs: &mut Prefs) {
        prefs.insert("mod.calendar.url".into(), self.url.clone());
    }

    fn note(&self) -> Option<String> {
        if self.url.is_empty() { Some("Add an iCal link".into()) } else { self.error.clone() }
    }

    fn field(&self) -> Option<(&'static str, String)> {
        Some(("iCal link (Google or Outlook's secret address)", self.url.clone()))
    }

    fn set_field(&mut self, s: String) {
        if s != self.url {
            (self.url, self.events, self.error, self.due) = (s, Vec::new(), None, Instant::now());
        }
    }
}

impl Calendar {
    fn face_at(&self, now: Min) -> Face {
        if self.url.is_empty() {
            return vec![glyph("\u{E787}"), dim("Calendar")];
        }
        calendar_face(self.next.as_ref(), now)
    }
}

/// A spot to forecast for: (latitude, longitude, its name).
type Spot = (f64, f64, String);

/// The current temperature and sky for a named place, from Open-Meteo every half hour.
pub struct Weather {
    place: String,
    spot: Option<Spot>,
    now: Option<(f64, u32)>,
    due: Instant,
    inbox: Inbox<(Spot, f64, u32)>,
    error: Option<String>,
}

impl Weather {
    pub fn load(prefs: &Prefs) -> Self {
        let pref = |k: &str| prefs.get(&format!("mod.weather.{k}")).cloned().unwrap_or_default();
        let place = pref("place");
        let spot = match (pref("lat").parse(), pref("lon").parse()) {
            (Ok(lat), Ok(lon)) if !place.is_empty() => Some((lat, lon, pref("name"))),
            _ => None,
        };
        Self { place, spot, now: None, due: Instant::now(), inbox: Inbox::default(), error: None }
    }
}

/// Open-Meteo's geocoder: the best match for a typed place.
fn find_spot(place: &str) -> Result<Spot, String> {
    let text = get(&format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=1", escape(place)))?;
    let read = || -> windows::core::Result<Spot> {
        let first = JsonObject::Parse(&HSTRING::from(text.as_str()))?.GetNamedArray(h!("results"))?.GetObjectAt(0)?;
        Ok((first.GetNamedNumber(h!("latitude"))?, first.GetNamedNumber(h!("longitude"))?, first.GetNamedString(h!("name"))?.to_string_lossy()))
    };
    read().map_err(|_| format!("No place called {place}"))
}

fn forecast(spot: &Spot) -> Result<(f64, u32), String> {
    let text = get(&format!("https://api.open-meteo.com/v1/forecast?latitude={:.3}&longitude={:.3}&current=temperature_2m,weather_code", spot.0, spot.1))?;
    let read = || -> windows::core::Result<(f64, u32)> {
        let current = JsonObject::Parse(&HSTRING::from(text.as_str()))?.GetNamedObject(h!("current"))?;
        Ok((current.GetNamedNumber(h!("temperature_2m"))?, current.GetNamedNumber(h!("weather_code"))? as u32))
    };
    read().map_err(|e| e.message())
}

/// A WMO weather code in a word or two.
pub fn sky(code: u32) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51..=57 => "Drizzle",
        61..=67 => "Rain",
        71..=77 => "Snow",
        80..=82 => "Showers",
        85 | 86 => "Snow showers",
        95..=99 => "Storm",
        _ => "",
    }
}

impl Module for Weather {
    fn poll(&mut self) -> bool {
        let now = Instant::now();
        if !self.place.is_empty() && now >= self.due {
            self.due = now + WEATHER_EVERY;
            let (place, spot) = (self.place.clone(), self.spot.clone());
            fetch_in("weather", &self.inbox, move || {
                let spot = match spot {
                    Some(s) => s,
                    None => find_spot(&place)?,
                };
                let (temp, code) = forecast(&spot)?;
                Ok((spot, temp, code))
            });
        }
        let Some(got) = self.inbox.lock().unwrap().take() else { return false };
        match got {
            Ok((spot, temp, code)) => {
                log(format!("weather: {:.1}° code {code} at {}", temp, spot.2));
                (self.spot, self.now, self.error) = (Some(spot), Some((temp, code)), None);
            }
            Err(e) => {
                log(format!("weather: {e}"));
                self.error = Some(e);
                self.due = now + RETRY;
            }
        }
        true
    }

    fn face(&self) -> Face {
        match self.now {
            Some((temp, code)) => vec![bright(format!("{}\u{B0}", temp.round() as i64)), dim(sky(code))],
            None => vec![dim("Weather")],
        }
    }

    fn save(&self, prefs: &mut Prefs) {
        prefs.insert("mod.weather.place".into(), self.place.clone());
        let (lat, lon, name) = self.spot.clone().map_or((String::new(), String::new(), String::new()), |s| (s.0.to_string(), s.1.to_string(), s.2));
        prefs.insert("mod.weather.lat".into(), lat);
        prefs.insert("mod.weather.lon".into(), lon);
        prefs.insert("mod.weather.name".into(), name);
    }

    fn note(&self) -> Option<String> {
        if self.place.is_empty() {
            return Some("Type a place".into());
        }
        self.error.clone().or_else(|| self.spot.as_ref().map(|s| format!("{} \u{B7} Open-Meteo", s.2)))
    }

    fn field(&self) -> Option<(&'static str, String)> {
        Some(("Place (a town or city)", self.place.clone()))
    }

    fn set_field(&mut self, s: String) {
        if s != self.place {
            (self.place, self.spot, self.now, self.error, self.due) = (s, None, None, None, Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i64, m: u32, d: u32, h: i64, min: i64) -> Min {
        days_from_civil(y, m, d) * 1440 + h * 60 + min
    }

    #[test]
    fn dates_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(weekday(days_from_civil(2026, 10, 27)), 1); // a Tuesday
        for z in [-1000, 0, 59, 20_000, 20_753] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(from_systemtime(&systemtime(at(2026, 10, 27, 9, 5))), at(2026, 10, 27, 9, 5));
    }

    const ICS: &str = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Stand\r\n  up\\, daily\r\nDTSTART;TZID=Europe/Paris:20261019T093000\r\nDTEND;TZID=Europe/Paris:20261019T094500\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR\r\nEXDATE;TZID=Europe/Paris:20261028T093000\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID;TZID=Europe/Paris:20261029T093000\r\nSUMMARY:Stand up (moved)\r\nDTSTART;TZID=Europe/Paris:20261029T110000\r\nDURATION:PT15M\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:b\r\nSUMMARY:Review\r\nDTSTART:20261027T130000Z\r\nDTEND:20261027T140000Z\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:c\r\nSUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20261027\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Gone\r\nSTATUS:CANCELLED\r\nDTSTART:20261027T120000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn ics_next_up_follows_rules_exceptions_and_moves() {
        // UTC is an hour behind here.
        let events = parse_ics(ICS, &|t| t + 60);
        assert_eq!(events.len(), 5);
        assert_eq!(events[0].summary, "Stand up, daily");
        assert_eq!(events[0].len, 15);
        // Tuesday 08:00: the stand-up at 09:30 is next (the all-day and cancelled ones don't count).
        assert_eq!(next_up(&events, at(2026, 10, 27, 8, 0)), Some((at(2026, 10, 27, 9, 30), 15, "Stand up, daily".into())));
        // During it, it's on now.
        assert_eq!(next_up(&events, at(2026, 10, 27, 9, 40)).map(|n| n.0), Some(at(2026, 10, 27, 9, 30)));
        // After it, the review at 13:00 UTC, 14:00 here.
        assert_eq!(next_up(&events, at(2026, 10, 27, 10, 0)).map(|n| (n.0, n.2)), Some((at(2026, 10, 27, 14, 0), "Review".into())));
        // Wednesday's is excluded, so Thursday's, which moved to 11:00.
        assert_eq!(next_up(&events, at(2026, 10, 27, 15, 0)).map(|n| (n.0, n.2)), Some((at(2026, 10, 29, 11, 0), "Stand up (moved)".into())));
        // Friday's comes back to 09:30; nothing at the weekend.
        assert_eq!(next_up(&events, at(2026, 10, 29, 12, 0)).map(|n| n.0), Some(at(2026, 10, 30, 9, 30)));
        assert_eq!(next_up(&events, at(2026, 10, 30, 10, 0)).map(|n| n.0), Some(at(2026, 11, 2, 9, 30)));
    }

    #[test]
    fn rules_count_until_and_monthly_weekdays() {
        let to_local = |t| t;
        let rule = |r: &str| parse_rule(r, &to_local).unwrap();
        let ev = |start, r: &str| Event { start, len: 60, rule: Some(rule(r)), ..Default::default() };
        let start = at(2026, 1, 5, 10, 0); // a Monday
        let n = |e: &Event| occurrences(e, at(2026, 1, 1, 0, 0), at(2027, 1, 1, 0, 0)).len();
        assert_eq!(n(&ev(start, "FREQ=DAILY;COUNT=3")), 3);
        assert_eq!(n(&ev(start, "FREQ=DAILY;INTERVAL=2;UNTIL=20260114T235959Z")), 5);
        assert_eq!(n(&ev(start, "FREQ=WEEKLY;INTERVAL=2;COUNT=4")), 4);
        // The second Tuesday of each month: 13 January, 10 February, ...
        let second_tue = occurrences(&ev(start, "FREQ=MONTHLY;BYDAY=2TU"), start, at(2026, 3, 1, 0, 0));
        assert_eq!(second_tue, [at(2026, 1, 13, 10, 0), at(2026, 2, 10, 10, 0)]);
        // The last day of each month.
        let last = occurrences(&ev(start, "FREQ=MONTHLY;BYMONTHDAY=-1"), start, at(2026, 3, 1, 0, 0));
        assert_eq!(last, [at(2026, 1, 31, 10, 0), at(2026, 2, 28, 10, 0)]);
        assert_eq!(n(&ev(start, "FREQ=YEARLY")), 1);
        assert!(parse_rule("FREQ=HOURLY", &to_local).is_none());
        assert_eq!(parse_duration("P1DT2H"), Some(1560));
    }

    #[test]
    fn weather_words_and_short_names() {
        assert_eq!([sky(0), sky(3), sky(63), sky(96)], ["Clear", "Cloudy", "Rain", "Storm"]);
        assert_eq!(short("A very long meeting name indeed"), "A very long meeting n\u{2026}");
    }
}
