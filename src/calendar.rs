//! Lumen: the next two weeks of one shared iCloud calendar, shown as a glass card on Home.
//!
//! The calendar's public link lives in `calendar.json` beside the preferences file, written
//! there by hand over SSH. It is never part of the preferences, so nothing that copies or
//! exports settings carries it, and it never reaches the log: anyone holding the link can read
//! the calendar. The file is read again on every refresh, so dropping it in or replacing the
//! link needs no restart. All HTTP stays on one worker thread; the card goes quiet whenever
//! iCloud cannot be reached.
//!
//! The feed is iCalendar text. Repeating events are expanded with `rrule`, skipped repeats
//! (EXDATE) dropped, moved ones (RECURRENCE-ID) listed at their new time, and every time shown
//! in UK local time.
use crate::{
    model::{HomeWidget, Preferences, WidgetPosition},
    state::Page,
};
use chrono::{DateTime, Offset, TimeZone, Utc};
use chrono_tz::{Europe::London, Tz};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};
use time::{Date, Month, OffsetDateTime, Time, UtcOffset};

/// How often a shown card asks iCloud again.
pub const REFRESH: i64 = 900;
/// Retried sooner while the file is missing, so a newly placed file shows within a minute.
const RETRY_NOT_SET_UP: i64 = 60;
const RETRY_FAILED: i64 = 300;
/// A list older than this is dropped when iCloud stays unreachable.
const STALE: i64 = 6 * 3600;
pub const LOOK_AHEAD_DAYS: i64 = 14;
/// The whole feed, every event ever, comes back on each fetch: about 250 KB in Dec 2026.
const LIMIT: usize = 4 * 1024 * 1024;
const FILE_LIMIT: u64 = 8 * 1024;
const URL_LIMIT: usize = 2048;
const TITLE_LIMIT: usize = 120;
/// The most showings one repeating event may add to the fortnight.
const OCCURRENCE_LIMIT: u16 = 500;
pub const FILE_NAME: &str = "calendar.json";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub position: WidgetPosition,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            position: HomeWidget::Calendar.default_position(),
        }
    }
}
pub fn deserialize_settings<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Settings, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(deserializer)?).unwrap_or_default())
}

/// `calendar.json`: `{"url": "https://p…-caldav.icloud.com/published/2/…"}`. The `webcal://`
/// form iCloud shares is accepted and read over HTTPS.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Config {
    pub url: String,
}
impl Config {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let config: Self = serde_json::from_slice(bytes).ok()?;
        let url = config.url.trim();
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("webcal://"))?;
        let host = rest.split('/').next().unwrap_or_default();
        let valid = !host.is_empty()
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b':'))
            && rest.len() <= URL_LIMIT
            && rest.bytes().all(|c| c.is_ascii_graphic());
        valid.then(|| Self {
            url: format!("https://{rest}"),
        })
    }
}
pub fn config_path(preferences: &Path) -> PathBuf {
    preferences.with_file_name(FILE_NAME)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub title: String,
    /// The day it is listed under: its start day, or today for one already under way.
    pub day: Date,
    /// None for all-day events and for timed ones that began before today.
    pub start: Option<OffsetDateTime>,
    /// When a timed event finishes, so the card drops it once it is over. None for all-day.
    pub end: Option<OffsetDateTime>,
}

fn clean_title(value: &str) -> String {
    let title: String = value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    title.chars().take(TITLE_LIMIT).collect()
}

/// A DTSTART, DTEND, EXDATE or RECURRENCE-ID value: a whole day, or a moment in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stamp {
    Day(Date),
    At(DateTime<Tz>),
}
impl Stamp {
    /// What an override's RECURRENCE-ID is matched against: seconds since 1970, a whole day
    /// counting as its midnight in UTC — which is how all-day repeats are expanded.
    fn key(self) -> i64 {
        match self {
            Self::Day(day) => day.with_time(Time::MIDNIGHT).assume_utc().unix_timestamp(),
            Self::At(at) => at.timestamp(),
        }
    }
}

fn parse_date(value: &str) -> Option<Date> {
    if value.len() != 8 || !value.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let month = Month::try_from(value[4..6].parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(value[..4].parse().ok()?, month, value[6..].parse().ok()?).ok()
}

/// `20261207T183000`, `20261207T183000Z`, or `20261207` with `VALUE=DATE`. A time with no zone
/// of its own is read as UK time.
fn parse_stamp(value: &str, tzid: Option<&str>, day: bool) -> Option<Stamp> {
    let value = value.trim();
    if day || value.len() == 8 {
        return parse_date(value).map(Stamp::Day);
    }
    let (date, clock) = value.split_once('T')?;
    let (clock, utc) = match clock.strip_suffix('Z') {
        Some(clock) => (clock, true),
        None => (clock, false),
    };
    if clock.len() != 6 || !clock.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let date = parse_date(date)?;
    let (hour, minute, second) = (
        clock[..2].parse().ok()?,
        clock[2..4].parse().ok()?,
        clock[4..].parse().ok()?,
    );
    let zone = if utc {
        Tz::UTC
    } else {
        tzid.and_then(|name| name.trim_matches('"').parse().ok())
            .unwrap_or(London)
    };
    let local = zone.with_ymd_and_hms(
        date.year(),
        date.month() as u32,
        date.day().into(),
        hour,
        minute,
        second,
    );
    // A clock time skipped by a spring change is read as the moment after it.
    let at = local.earliest().or_else(|| {
        zone.with_ymd_and_hms(
            date.year(),
            date.month() as u32,
            date.day().into(),
            hour + 1,
            minute,
            second,
        )
        .earliest()
    })?;
    Some(Stamp::At(at))
}

/// Undoes iCalendar's text escapes: `\n`, `\,`, `\;` and `\\`.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push(' '),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// One content line split into its name, its parameters and its value. A colon inside a quoted
/// parameter does not end the parameters.
type Line<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);

fn split_line(line: &str) -> Option<Line<'_>> {
    let mut quoted = false;
    let colon = line.char_indices().find_map(|(i, c)| {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => return Some(i),
            _ => {}
        }
        None
    })?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut parts = head.split(';');
    let name = parts.next()?;
    let params = parts.filter_map(|part| part.split_once('=')).collect();
    Some((name, params, value))
}

#[derive(Default)]
struct Raw {
    uid: String,
    title: String,
    start: Option<Stamp>,
    end: Option<Stamp>,
    rule: Option<String>,
    skipped: Vec<Stamp>,
    moved_from: Option<Stamp>,
    cancelled: bool,
}

fn stamp_of(params: &[(&str, &str)], value: &str) -> Option<Stamp> {
    let tzid = params
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("TZID"))
        .map(|(_, value)| *value);
    let day = params.iter().any(|(key, value)| {
        key.eq_ignore_ascii_case("VALUE") && value.eq_ignore_ascii_case("DATE")
    });
    parse_stamp(value, tzid, day)
}

/// Every VEVENT in the feed, with VTIMEZONE and VALARM content left out — zone names are looked
/// up in the bundled time-zone tables instead.
fn read_events(text: &str) -> Option<Vec<Raw>> {
    // Unfold: a line starting with a space or tab continues the one before it.
    let mut lines: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        match (line.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => lines.push(line.to_owned()),
        }
    }
    if !lines
        .iter()
        .any(|line| line.trim().eq_ignore_ascii_case("BEGIN:VCALENDAR"))
    {
        return None;
    }
    let mut events = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut current = Raw::default();
    for line in &lines {
        let Some((name, params, value)) = split_line(line) else {
            continue;
        };
        let name = name.to_ascii_uppercase();
        match name.as_str() {
            "BEGIN" => {
                let component = value.trim().to_ascii_uppercase();
                if component == "VEVENT" {
                    current = Raw::default();
                }
                stack.push(component);
                continue;
            }
            "END" => {
                if stack.pop().as_deref() == Some("VEVENT") {
                    events.push(std::mem::take(&mut current));
                }
                continue;
            }
            _ => {}
        }
        if stack.last().map(String::as_str) != Some("VEVENT") {
            continue;
        }
        match name.as_str() {
            "UID" => current.uid = value.trim().to_owned(),
            "SUMMARY" => current.title = clean_title(&unescape(value)),
            "DTSTART" => current.start = stamp_of(&params, value),
            "DTEND" => current.end = stamp_of(&params, value),
            "RRULE" => current.rule = Some(value.trim().to_owned()),
            "EXDATE" => current
                .skipped
                .extend(value.split(',').filter_map(|one| stamp_of(&params, one))),
            "RECURRENCE-ID" => current.moved_from = stamp_of(&params, value),
            "STATUS" => current.cancelled = value.trim().eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    Some(events)
}

/// One showing of an event, before it is placed on the card.
#[derive(Clone, Copy)]
enum Span {
    Days(Date, Date),
    Times(DateTime<Tz>, DateTime<Tz>),
}

fn uk(at: DateTime<Tz>) -> Option<OffsetDateTime> {
    let local = at.with_timezone(&London);
    let offset = UtcOffset::from_whole_seconds(local.offset().fix().local_minus_utc()).ok()?;
    Some(
        OffsetDateTime::from_unix_timestamp(at.timestamp())
            .ok()?
            .to_offset(offset),
    )
}

/// Each showing of `event` that could touch the window starting at `from`, as spans. A repeat
/// rule `rrule` cannot read gives the first showing only.
fn expand(
    event: &Raw,
    from: DateTime<Tz>,
    until: DateTime<Tz>,
    moved: &HashSet<(String, i64)>,
) -> Vec<Span> {
    let Some(start) = event.start else {
        return Vec::new();
    };
    let span = match (start, event.end) {
        (Stamp::Day(first), Some(Stamp::Day(last))) if last > first => Span::Days(first, last),
        (Stamp::Day(first), _) => Span::Days(first, first.next_day().unwrap_or(first)),
        (Stamp::At(first), Some(Stamp::At(last))) if last >= first => Span::Times(first, last),
        (Stamp::At(first), _) => Span::Times(first, first),
    };
    let Some(rule) = &event.rule else {
        return vec![span];
    };
    // All-day repeats run on midnight UTC, so no clock change can move them to another day.
    let (dt_start, length) = match span {
        Span::Days(first, last) => (
            Utc.from_utc_datetime(
                &chrono::NaiveDate::from_ymd_opt(
                    first.year(),
                    first.month() as u32,
                    first.day().into(),
                )
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .unwrap_or_default(),
            )
            .with_timezone(&rrule::Tz::UTC),
            chrono::Duration::days((last - first).whole_days()),
        ),
        Span::Times(first, last) => (
            first.with_timezone(&rrule::Tz::Tz(first.timezone())),
            last - first,
        ),
    };
    let set = rule
        .parse::<rrule::RRule<rrule::Unvalidated>>()
        .and_then(|rule| rule.build(dt_start));
    let Ok(mut set) = set else {
        eprintln!("Lumen calendar: a repeat rule could not be read; showing its first date only");
        return vec![span];
    };
    for skipped in &event.skipped {
        let at = match (*skipped, span) {
            (Stamp::At(at), Span::Times(..)) => at.with_timezone(&rrule::Tz::Tz(at.timezone())),
            (Stamp::Day(day), Span::Days(..)) => rrule::Tz::UTC
                .timestamp_opt(Stamp::Day(day).key(), 0)
                .single()
                .unwrap_or(dt_start),
            (Stamp::At(at), Span::Days(..)) => {
                let day = at.with_timezone(&London).date_naive();
                rrule::Tz::UTC.from_utc_datetime(&day.and_hms_opt(0, 0, 0).unwrap_or_default())
            }
            (Stamp::Day(_), Span::Times(..)) => continue,
        };
        set = set.exdate(at);
    }
    let after = (from - length - chrono::Duration::days(1)).with_timezone(&rrule::Tz::UTC);
    let before = until.with_timezone(&rrule::Tz::UTC);
    set.after(after)
        .before(before)
        .all(OCCURRENCE_LIMIT)
        .dates
        .into_iter()
        .filter(|at| !moved.contains(&(event.uid.clone(), at.timestamp())))
        .filter_map(|at| match span {
            Span::Days(..) => {
                let day =
                    Date::from_julian_day((at.timestamp().div_euclid(86_400) + 2_440_588) as i32)
                        .ok()?;
                let last = day + time::Duration::days(length.num_days());
                Some(Span::Days(day, last))
            }
            Span::Times(first, _) => {
                let at = at.with_timezone(&first.timezone());
                Some(Span::Times(at, at + length))
            }
        })
        .collect()
}

/// Puts one showing on the card's list: under its start day, or under today without a time
/// when it began before today and is still going. None when it is over or past the fortnight.
fn place(title: &str, span: Span, today: Date, last_day: Date) -> Option<Event> {
    match span {
        Span::Times(start, end) => {
            let (start, end) = (uk(start)?, uk(end)?);
            if start.date() > last_day {
                None
            } else if start.date() >= today {
                Some(Event {
                    title: title.to_owned(),
                    day: start.date(),
                    start: Some(start),
                    end: Some(end),
                })
            } else if end.date() > today || (end.date() == today && end.time() > Time::MIDNIGHT) {
                Some(Event {
                    title: title.to_owned(),
                    day: today,
                    start: None,
                    end: Some(end),
                })
            } else {
                None
            }
        }
        // All-day end dates are exclusive.
        Span::Days(start, end) => {
            if start > last_day || end <= today {
                None
            } else {
                Some(Event {
                    title: title.to_owned(),
                    day: start.max(today),
                    start: None,
                    end: None,
                })
            }
        }
    }
}

/// The iCalendar feed as the card's list for the fortnight from `today`, in UK local time:
/// sorted by day, all-day first, then by start time. None when the reply is not a calendar.
pub fn parse_feed(text: &str, today: Date) -> Option<Vec<Event>> {
    let raw = read_events(text)?;
    let last_day = today + time::Duration::days(LOOK_AHEAD_DAYS - 1);
    let midnight = |day: Date| {
        London
            .with_ymd_and_hms(day.year(), day.month() as u32, day.day().into(), 0, 0, 0)
            .earliest()
    };
    let (from, until) = (midnight(today)?, midnight(last_day.next_day()?)?);
    let moved: HashSet<(String, i64)> = raw
        .iter()
        .filter_map(|event| Some((event.uid.clone(), event.moved_from?.key())))
        .collect();
    let mut events = Vec::new();
    for event in &raw {
        if event.cancelled || event.title.is_empty() {
            continue;
        }
        let spans = if event.moved_from.is_some() {
            // A moved showing is its own one-off event.
            let single = Raw {
                start: event.start,
                end: event.end,
                ..Raw::default()
            };
            expand(&single, from, until, &moved)
        } else {
            expand(event, from, until, &moved)
        };
        events.extend(
            spans
                .into_iter()
                .filter_map(|span| place(&event.title, span, today, last_day)),
        );
    }
    events.sort_by(|a, b| {
        (a.day, a.start.is_some(), a.start, &a.title).cmp(&(
            b.day,
            b.start.is_some(),
            b.start,
            &b.title,
        ))
    });
    Some(events)
}

#[derive(Debug, PartialEq, Eq)]
enum Problem {
    NotSetUp,
    Unavailable,
}
struct Job {
    today: Date,
}
type Reply = Result<Vec<Event>, Problem>;

pub struct Service {
    sender: Option<mpsc::SyncSender<Job>>,
    receiver: mpsc::Receiver<Reply>,
}
impl Service {
    pub fn new(preferences: &Path, enabled: bool) -> Result<Self, String> {
        let (sender, jobs) = mpsc::sync_channel::<Job>(1);
        let (results, receiver) = mpsc::sync_channel(1);
        if !enabled {
            return Ok(Self {
                sender: None,
                receiver,
            });
        }
        let path = config_path(preferences);
        thread::Builder::new()
            .name("calendar".into())
            .spawn(move || {
                let agent = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(20)))
                    .https_only(true)
                    .max_redirects(3)
                    .proxy(None)
                    .http_status_as_error(false)
                    .build()
                    .new_agent();
                while let Ok(job) = jobs.recv() {
                    if results.send(fetch(&agent, &path, &job)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            sender: Some(sender),
            receiver,
        })
    }
}

fn read_config(path: &Path) -> Option<Config> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(FILE_LIMIT)
        .read_to_end(&mut bytes)
        .ok()?;
    Config::parse(&bytes)
}

fn fetch(agent: &ureq::Agent, path: &Path, job: &Job) -> Reply {
    let Some(config) = read_config(path) else {
        return Err(Problem::NotSetUp);
    };
    let response = agent
        .get(&config.url)
        .header("Accept", "text/calendar")
        .header("User-Agent", "Lumen")
        .call();
    let mut response = match response {
        Ok(response) => response,
        Err(error) => {
            // The error can carry the link, which is a secret: name its kind only.
            let kind = match error {
                ureq::Error::Timeout(_) => "timed out",
                ureq::Error::HostNotFound => "host not found",
                ureq::Error::Io(_) => "network error",
                ureq::Error::TooManyRedirects => "too many redirects",
                _ => "request failed",
            };
            eprintln!("Lumen calendar: iCloud unreachable: {kind}");
            return Err(Problem::Unavailable);
        }
    };
    if !response.status().is_success() {
        eprintln!("Lumen calendar: iCloud answered {}", response.status());
        return Err(Problem::Unavailable);
    }
    let mut bytes = Vec::new();
    if response
        .body_mut()
        .as_reader()
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > LIMIT
    {
        eprintln!("Lumen calendar: the feed could not be read in full");
        return Err(Problem::Unavailable);
    }
    parse_feed(&String::from_utf8_lossy(&bytes), job.today).ok_or_else(|| {
        eprintln!("Lumen calendar: the reply was not a calendar");
        Problem::Unavailable
    })
}

#[derive(Default)]
pub struct Calendar {
    pub events: Option<Vec<Event>>,
    pub not_set_up: bool,
    pending: bool,
    next: i64,
    fetched: i64,
}
impl Calendar {
    /// Asks again every `REFRESH` seconds while the card is shown on Home.
    pub fn tick(
        &mut self,
        service: &Service,
        preferences: &Preferences,
        page: Page,
        visible: bool,
        now: OffsetDateTime,
    ) -> bool {
        let mut changed = false;
        let seconds = now.unix_timestamp();
        if preferences.calendar.enabled
            && visible
            && page == Page::Home
            && !self.pending
            && seconds >= self.next
            && let Some(sender) = &service.sender
            && sender.try_send(Job { today: now.date() }).is_ok()
        {
            self.pending = true;
        }
        while let Ok(reply) = service.receiver.try_recv() {
            self.pending = false;
            match reply {
                Ok(events) => {
                    self.events = Some(events);
                    self.not_set_up = false;
                    self.fetched = seconds;
                    self.next = seconds + REFRESH;
                }
                Err(Problem::NotSetUp) => {
                    self.events = None;
                    self.not_set_up = true;
                    self.next = seconds + RETRY_NOT_SET_UP;
                }
                Err(Problem::Unavailable) => {
                    self.not_set_up = false;
                    if seconds - self.fetched > STALE {
                        self.events = None;
                    }
                    self.next = seconds + RETRY_FAILED;
                }
            }
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
#[path = "calendar-tests.rs"]
mod tests;
