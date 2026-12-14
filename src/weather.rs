//! Open-Meteo data and request scheduling. API/cache temperatures remain Celsius;
//! presentation units never change the request or invalidate a cached reading.
use crate::i18n::Language;
use crate::model::Preferences;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::HashSet;

pub const REFRESH_SECONDS: i64 = 15 * 60;
pub const MAX_CACHE_AGE: i64 = 6 * 60 * 60;
const RETRY_SECONDS: i64 = 5 * 60;
const INITIAL_RETRY_SECONDS: [i64; 5] = [10, 20, 30, 60, 120];

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Location {
    pub name: String,
    pub region: String,
    pub country: String,
    pub latitude: f64,
    pub longitude: f64,
}
impl Location {
    pub fn parse(value: &Value) -> Option<Self> {
        let latitude = value.get("latitude")?.as_f64()?;
        let longitude = value.get("longitude")?.as_f64()?;
        let name = label(value.get("name"));
        if name.is_empty()
            || !latitude.is_finite()
            || !longitude.is_finite()
            || latitude.abs() > 90.
            || longitude.abs() > 180.
        {
            return None;
        }
        Some(Self {
            name,
            region: label(value.get("region").or_else(|| value.get("admin1"))),
            country: label(value.get("country")),
            latitude,
            longitude,
        })
    }
    pub fn key(&self) -> String {
        format!(
            "{:.4},{:.4}",
            if self.latitude == 0. {
                0.
            } else {
                self.latitude
            },
            if self.longitude == 0. {
                0.
            } else {
                self.longitude
            }
        )
    }
    pub fn detail(&self) -> String {
        let mut parts = Vec::new();
        for part in [&self.region, &self.country] {
            if !part.is_empty() && part != &self.name && !parts.contains(&part.as_str()) {
                parts.push(part.as_str());
            }
        }
        parts.join(", ")
    }
}
fn label(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect()
}
pub fn deserialize_location<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Location>, D::Error> {
    Ok(Location::parse(&Value::deserialize(deserializer)?))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    #[default]
    Celsius,
    Fahrenheit,
}
impl Unit {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Celsius => "°C",
            Self::Fahrenheit => "°F",
        }
    }
}
pub fn deserialize_unit<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Unit, D::Error> {
    Ok(
        if Value::deserialize(deserializer)?.as_str() == Some("fahrenheit") {
            Unit::Fahrenheit
        } else {
            Unit::Celsius
        },
    )
}
pub fn deserialize_enabled<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(deserializer)? != Value::Bool(false))
}
pub fn format_temperature(celsius: f64, unit: Unit) -> String {
    let value = if unit == Unit::Fahrenheit {
        celsius * 9. / 5. + 32.
    } else {
        celsius
    };
    // Match JavaScript Math.round, including negative half-degree ties.
    format!("{}{}", (value + 0.5).floor() as i32, unit.symbol())
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Reading {
    pub temperature: f64,
    pub code: u8,
    pub is_day: bool,
}
impl Reading {
    pub fn valid(self) -> bool {
        self.temperature.is_finite()
            && (-100.0..=70.0).contains(&self.temperature)
            && self.code <= 99
    }
}
pub fn parse_reading(value: &Value) -> Result<Reading, String> {
    let current = &value["current"];
    let temperature = current["temperature_2m"].as_f64();
    let code = current["weather_code"]
        .as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=99.0).contains(n));
    let day = current["is_day"].as_f64().filter(|n| *n == 0. || *n == 1.);
    if let (Some(temperature), Some(code), Some(day)) = (temperature, code, day) {
        let reading = Reading {
            temperature,
            code: code as u8,
            is_day: day == 1.,
        };
        if reading.valid() {
            return Ok(reading);
        }
    }
    Err("The weather service returned an unreadable reading.".into())
}
pub fn parse_locations(value: &Value) -> Result<Vec<Location>, String> {
    if !value.is_object()
        || value["error"] == true
        || value.get("results").is_some_and(|v| !v.is_array())
    {
        return Err("The location service returned an unreadable response.".into());
    }
    let mut seen = HashSet::new();
    Ok(value
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(20)
        .filter_map(Location::parse)
        .filter(|place| seen.insert(place.key()))
        .take(6)
        .collect())
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Cache {
    pub key: String,
    pub updated_at: i64,
    pub reading: Reading,
    /// The daily forecast from the same request, today first; empty in older caches.
    #[serde(default)]
    pub days: Vec<Day>,
}

/// One day of the daily forecast, at the location's own date.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Day {
    /// Julian day number of the location's date, so stale days can be skipped.
    pub day: i32,
    pub code: u8,
    /// The day's high, in Celsius like every cached temperature.
    pub high: f64,
    /// Lumen: the day's strongest sustained wind at 10 m, in km/h; None in older caches.
    #[serde(default)]
    pub wind: Option<f64>,
}

/// Lumen: no day is marked windy unless its wind reaches this, in km/h.
pub const WINDY_FLOOR_KMH: f64 = 20.;
/// Lumen: a day is marked if its wind is at least this share of the windiest day's.
pub const WINDY_SHARE: f64 = 0.85;
/// Lumen: at most this many days are marked.
pub const WINDY_MAX_DAYS: usize = 3;

/// Lumen: which of `days` are the windy ones, in the same order. The windiest day, plus up
/// to two more close to it; none at all in a calm week. Ties keep the earlier day.
pub fn windy_days(days: &[Day]) -> Vec<bool> {
    let mut marked = vec![false; days.len()];
    let Some(top) = days.iter().filter_map(|day| day.wind).reduce(f64::max) else {
        return marked;
    };
    if top < WINDY_FLOOR_KMH {
        return marked;
    }
    let mut ranked: Vec<(usize, f64)> = days
        .iter()
        .enumerate()
        .filter_map(|(index, day)| Some((index, day.wind?)))
        .filter(|(_, wind)| *wind >= WINDY_FLOOR_KMH && *wind >= top * WINDY_SHARE)
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    for (index, _) in ranked.into_iter().take(WINDY_MAX_DAYS) {
        marked[index] = true;
    }
    marked
}

impl Day {
    /// The day as a reading, for its daytime condition and icon.
    pub fn reading(self) -> Reading {
        Reading {
            temperature: self.high,
            code: self.code,
            is_day: true,
        }
    }
}

/// Reads Open-Meteo's `daily` block. Any unreadable day is dropped, never the reading.
pub fn parse_days(value: &Value) -> Vec<Day> {
    let daily = &value["daily"];
    let (Some(dates), Some(codes), Some(highs)) = (
        daily["time"].as_array(),
        daily["weather_code"].as_array(),
        daily["temperature_2m_max"].as_array(),
    ) else {
        return Vec::new();
    };
    // Lumen: wind is optional; a missing or unreadable figure leaves the day unmarked.
    let winds = daily["wind_speed_10m_max"].as_array();
    dates
        .iter()
        .zip(codes)
        .zip(highs)
        .enumerate()
        .take(16)
        .filter_map(|(index, ((date, code), high))| {
            let mut parts = date.as_str()?.splitn(3, '-');
            let year = parts.next()?.parse().ok()?;
            let month = time::Month::try_from(parts.next()?.parse::<u8>().ok()?).ok()?;
            let day = time::Date::from_calendar_date(year, month, parts.next()?.parse().ok()?)
                .ok()?
                .to_julian_day();
            let code =
                code.as_f64()
                    .filter(|n| n.fract() == 0. && (0.0..=99.0).contains(n))? as u8;
            let high = high.as_f64().filter(|t| (-100.0..=70.0).contains(t))?;
            let wind = winds
                .and_then(|winds| winds.get(index))
                .and_then(Value::as_f64)
                .filter(|w| (0.0..=500.0).contains(w));
            Some(Day {
                day,
                code,
                high,
                wind,
            })
        })
        .collect()
}
impl Cache {
    pub fn age(&self, now: i64) -> Option<i64> {
        now.checked_sub(self.updated_at)
            .filter(|age| (0..=MAX_CACHE_AGE).contains(age) && self.reading.valid())
    }
}

pub struct Condition {
    pub key: &'static str,
    pub icon: &'static str,
}
pub fn condition(reading: Reading) -> Condition {
    let (key, icon) = match reading.code {
        0 if reading.is_day => ("clearSkies", "sun"),
        0 => ("clearNight", "moon"),
        1 if !reading.is_day => ("mostlyClear", "partly-cloudy-night"),
        1 => ("mostlyClear", "partly-cloudy"),
        2 if !reading.is_day => ("partlyCloudy", "partly-cloudy-night"),
        2 => ("partlyCloudy", "partly-cloudy"),
        3 => ("overcast", "cloud"),
        45 | 48 => ("fog", "fog"),
        51 | 53 | 55 | 56 | 57 => ("drizzle", "drizzle"),
        61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => ("rain", "rain"),
        71 | 73 | 75 | 77 | 85 | 86 => ("snow", "snow"),
        95 | 96 | 99 => ("thunderstorms", "storm"),
        _ => ("currentWeather", "cloud"),
    };
    Condition { key, icon }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Search {
        id: u64,
        query: String,
        language: Language,
    },
    Forecast {
        id: u64,
        location: Location,
    },
    Persist(Cache),
    ClearCache,
    ClearWidgetCache(u8),
}

#[derive(Default, Serialize)]
pub struct Weather {
    pub query: String,
    pub results: Vec<Location>,
    pub searching: bool,
    pub message: Option<String>,
    pub cache: Option<Cache>,
    pub failed: bool,
    pub loading: bool,
    #[serde(skip)]
    search_id: u64,
    #[serde(skip)]
    forecast_id: u64,
    #[serde(skip)]
    active_key: Option<String>,
    #[serde(skip)]
    pending: Option<(u64, String)>,
    #[serde(skip)]
    next_fetch: i64,
    #[serde(skip)]
    initial_failures: usize,
    #[serde(skip)]
    active_home: bool,
}
impl Weather {
    pub fn generations(&self) -> (u64, u64) {
        (self.search_id, self.forecast_id)
    }
    pub fn fetching(&self) -> bool {
        self.pending.is_some()
    }
    pub fn edit(&mut self, query: String) {
        self.query = query
            .chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect();
        self.cancel_search();
    }
    pub fn cancel_search(&mut self) {
        self.search_id += 1;
        self.results.clear();
        self.searching = false;
        self.message = None;
    }
    pub fn search(&mut self, language: Language) -> Option<Command> {
        if self.searching {
            return None;
        }
        self.cancel_search();
        let query = self.query.trim().to_owned();
        if query.chars().count() < 2 {
            self.message = Some("enterCity".into());
            return None;
        }
        self.searching = true;
        Some(Command::Search {
            id: self.search_id,
            query,
            language,
        })
    }
    pub fn accept_search(&mut self, id: u64, result: Result<Vec<Location>, String>) -> bool {
        if id != self.search_id || !self.searching {
            return false;
        }
        self.searching = false;
        match result {
            Ok(places) => {
                self.results = places;
                if self.results.is_empty() {
                    self.message = Some("noLocations".into());
                }
            }
            Err(_) => self.message = Some("searchUnavailable".into()),
        }
        true
    }
    pub fn invalidate_forecast(&mut self) {
        self.forecast_id += 1;
        self.pending = None;
        self.active_key = None;
        self.next_fetch = 0;
        self.initial_failures = 0;
        self.loading = false;
        self.failed = false;
    }
    pub fn remove_location(&mut self) {
        self.cancel_search();
        self.invalidate_forecast();
        self.cache = None;
    }
    pub fn reading(&self, location: &Location) -> Option<Reading> {
        self.cache
            .as_ref()
            .filter(|cache| cache.key == location.key())
            .map(|cache| cache.reading)
    }
    /// The cached daily forecast for `location`, today first.
    pub fn days(&self, location: &Location) -> &[Day] {
        self.cache
            .as_ref()
            .filter(|cache| cache.key == location.key())
            .map_or(&[], |cache| &cache.days)
    }
    pub fn sync(
        &mut self,
        preferences: &Preferences,
        home_visible: bool,
        now: i64,
    ) -> (Option<Command>, bool) {
        self.sync_widget(
            &preferences.weather_settings(crate::model::HomeWidget::Weather),
            home_visible,
            now,
        )
    }

    pub fn sync_widget(
        &mut self,
        config: &crate::model::WeatherWidgetSettings,
        home_visible: bool,
        now: i64,
    ) -> (Option<Command>, bool) {
        let before = (
            self.loading,
            self.failed,
            self.cache.as_ref().map(|c| (c.updated_at, c.reading)),
        );
        if self
            .cache
            .as_ref()
            .is_some_and(|cache| cache.age(now).is_none())
        {
            self.cache = None;
        }
        let key = config.location.as_ref().map(Location::key);
        if self.active_key != key {
            self.invalidate_forecast();
            self.active_key = key.clone();
        }
        let active = config.enabled && home_visible && key.is_some();
        if active && !self.active_home {
            self.next_fetch = 0;
        }
        self.active_home = active;
        let mut command = None;
        if !config.enabled || !home_visible || key.is_none() {
            if self.pending.take().is_some() {
                self.forecast_id += 1;
            }
            self.loading = false;
        } else if let Some(cache) = self.cache.as_ref().filter(|c| {
            Some(&c.key) == key.as_ref()
                && c.age(now).is_some_and(|age| age < REFRESH_SECONDS)
                // A cache from before the forecast style has no days: fetch them now.
                && (config.style != crate::model::WeatherStyle::Forecast || !c.days.is_empty())
        }) {
            self.loading = false;
            self.failed = false;
            self.next_fetch = cache.updated_at + REFRESH_SECONDS;
        } else if self.pending.is_none() && now >= self.next_fetch {
            self.forecast_id += 1;
            self.pending = key.clone().map(|key| (self.forecast_id, key));
            self.loading = self
                .cache
                .as_ref()
                .is_none_or(|cache| Some(&cache.key) != key.as_ref());
            command = config.location.clone().map(|location| Command::Forecast {
                id: self.forecast_id,
                location,
            });
        }
        if active && self.pending.is_some() {
            self.loading = self
                .cache
                .as_ref()
                .is_none_or(|cache| Some(&cache.key) != key.as_ref());
        }
        let changed = before
            != (
                self.loading,
                self.failed,
                self.cache.as_ref().map(|c| (c.updated_at, c.reading)),
            );
        (command, changed)
    }
    // The app keeps each reading's days (accept_forecast_with_days); tests use this form.
    #[cfg(test)]
    pub fn accept_forecast(
        &mut self,
        id: u64,
        key: &str,
        result: Result<Reading, String>,
        now: i64,
    ) -> (bool, Option<Command>) {
        self.accept_forecast_with_days(id, key, result, Vec::new(), now)
    }
    /// As `accept_forecast`, keeping the daily forecast that came with the reading.
    pub fn accept_forecast_with_days(
        &mut self,
        id: u64,
        key: &str,
        result: Result<Reading, String>,
        days: Vec<Day>,
        now: i64,
    ) -> (bool, Option<Command>) {
        if self
            .pending
            .as_ref()
            .is_none_or(|(pending, location)| *pending != id || location != key)
        {
            return (false, None);
        }
        self.pending = None;
        self.loading = false;
        match result {
            Ok(reading) if reading.valid() => {
                let cache = Cache {
                    key: key.into(),
                    updated_at: now,
                    reading,
                    days,
                };
                self.cache = Some(cache.clone());
                self.failed = false;
                self.initial_failures = 0;
                self.next_fetch = now + REFRESH_SECONDS;
                (true, Some(Command::Persist(cache)))
            }
            _ => {
                self.failed = true;
                if self
                    .cache
                    .as_ref()
                    .is_some_and(|cache| cache.age(now).is_none())
                {
                    self.cache = None;
                }
                let usable_cache = self.cache.as_ref().is_some_and(|cache| cache.key == key);
                let delay = if usable_cache {
                    RETRY_SECONDS
                } else {
                    let delay = INITIAL_RETRY_SECONDS
                        .get(self.initial_failures)
                        .copied()
                        .unwrap_or(RETRY_SECONDS);
                    self.initial_failures =
                        (self.initial_failures + 1).min(INITIAL_RETRY_SECONDS.len());
                    delay
                };
                self.next_fetch = now.saturating_add(delay);
                (true, None)
            }
        }
    }
}

#[cfg(test)]
#[path = "weather-tests.rs"]
mod tests;
