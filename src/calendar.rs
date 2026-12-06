//! Lumen: the next two weeks of one Home Assistant calendar, shown as a glass card on Home.
//!
//! The Home Assistant address, token and calendar entity live in `calendar.json` beside the
//! preferences file, written there by hand over SSH. They are never part of the preferences,
//! so nothing that copies or exports settings carries the token. The file is read again on
//! every refresh, so dropping it in or replacing the token needs no restart. All HTTP stays on
//! one worker thread; the card goes quiet whenever Home Assistant cannot be reached.
use crate::{
    model::{HomeWidget, Preferences, WidgetPosition},
    state::Page,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};
use time::{Date, Month, OffsetDateTime, Time, UtcOffset, format_description::well_known::Rfc3339};

/// How often a shown card asks Home Assistant again.
pub const REFRESH: i64 = 900;
/// Retried sooner while the file is missing, so a newly placed file shows within a minute.
const RETRY_NOT_SET_UP: i64 = 60;
const RETRY_FAILED: i64 = 300;
/// A list older than this is dropped when Home Assistant stays unreachable.
const STALE: i64 = 6 * 3600;
pub const LOOK_AHEAD_DAYS: i64 = 14;
const LIMIT: usize = 256 * 1024;
const FILE_LIMIT: u64 = 8 * 1024;
const TITLE_LIMIT: usize = 120;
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

/// `calendar.json`: `{"url": "http://192.168.1.21:8123", "token": "...", "entity": "calendar.family_life"}`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Config {
    pub url: String,
    pub token: String,
    pub entity: String,
}
impl Config {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut config: Self = serde_json::from_slice(bytes).ok()?;
        config.url = config.url.trim().trim_end_matches('/').to_owned();
        config.token = config.token.trim().to_owned();
        config.entity = config.entity.trim().to_owned();
        let address = config
            .url
            .strip_prefix("http://")
            .or_else(|| config.url.strip_prefix("https://"))?;
        let valid = !address.is_empty()
            && address.bytes().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b':' | b'[' | b']')
            })
            && !config.token.is_empty()
            && config.token.len() <= 1024
            && config.token.bytes().all(|c| c.is_ascii_graphic())
            && config.entity.strip_prefix("calendar.").is_some_and(|name| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            });
        valid.then_some(config)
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

fn parse_date(value: &str) -> Option<Date> {
    let mut parts = value.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || year.len() != 4 || month.len() != 2 || day.len() != 2 {
        return None;
    }
    let month = Month::try_from(month.parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(year.parse().ok()?, month, day.parse().ok()?).ok()
}

/// Home Assistant's `/api/calendars/<entity>` list, as days and times in the TV's time zone.
/// Events already over, or wholly before today, are dropped; the rest are sorted by day, all-day
/// first, then by start time.
pub fn parse_events(value: &Value, offset: UtcOffset, today: Date) -> Option<Vec<Event>> {
    let mut events = Vec::new();
    for item in value.as_array()? {
        let title = clean_title(item["summary"].as_str().unwrap_or_default());
        if title.is_empty() {
            continue;
        }
        let event = if let Some(start) = item["start"]["dateTime"].as_str() {
            let start = OffsetDateTime::parse(start, &Rfc3339)
                .ok()?
                .to_offset(offset);
            let end = item["end"]["dateTime"]
                .as_str()
                .and_then(|end| OffsetDateTime::parse(end, &Rfc3339).ok())
                .map(|end| end.to_offset(offset))
                .unwrap_or(start);
            if start.date() >= today {
                Event {
                    title,
                    day: start.date(),
                    start: Some(start),
                    end: Some(end),
                }
            } else if end > today.with_time(Time::MIDNIGHT).assume_offset(offset) {
                Event {
                    title,
                    day: today,
                    start: None,
                    end: Some(end),
                }
            } else {
                continue;
            }
        } else if let Some(start) = item["start"]["date"].as_str().and_then(parse_date) {
            // All-day end dates are exclusive.
            let end = item["end"]["date"]
                .as_str()
                .and_then(parse_date)
                .unwrap_or_else(|| start.next_day().unwrap_or(start));
            if start >= today {
                Event {
                    title,
                    day: start,
                    start: None,
                    end: None,
                }
            } else if end > today {
                Event {
                    title,
                    day: today,
                    start: None,
                    end: None,
                }
            } else {
                continue;
            }
        } else {
            continue;
        };
        events.push(event);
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
    offset: UtcOffset,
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
                    .timeout_global(Some(Duration::from_secs(8)))
                    .max_redirects(0)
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
    let start = job
        .today
        .with_time(Time::MIDNIGHT)
        .assume_offset(job.offset);
    let end = start + time::Duration::days(LOOK_AHEAD_DAYS);
    let (Ok(start), Ok(end)) = (start.format(&Rfc3339), end.format(&Rfc3339)) else {
        return Err(Problem::Unavailable);
    };
    let endpoint = format!("{}/api/calendars/{}", config.url, config.entity);
    let response = agent
        .get(&endpoint)
        .query("start", &start)
        .query("end", &end)
        .header("Authorization", &format!("Bearer {}", config.token))
        .header("Accept", "application/json")
        .header("User-Agent", "Lumen")
        .call();
    let mut response = match response {
        Ok(response) => response,
        Err(error) => {
            eprintln!("Lumen calendar: Home Assistant unreachable: {error}");
            return Err(Problem::Unavailable);
        }
    };
    if !response.status().is_success() {
        // The token never reaches the log; the status says whether it was refused.
        eprintln!(
            "Lumen calendar: Home Assistant answered {}",
            response.status()
        );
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
        return Err(Problem::Unavailable);
    }
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|value| parse_events(&value, job.offset, job.today))
        .ok_or(Problem::Unavailable)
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
            && sender
                .try_send(Job {
                    offset: now.offset(),
                    today: now.date(),
                })
                .is_ok()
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
