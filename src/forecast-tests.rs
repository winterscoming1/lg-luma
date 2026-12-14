use super::*;
use crate::{
    model::{HomeWidget, WeatherStyle, WidgetPosition},
    renderer::Draw,
    state::{Rect, Subpage},
    weather::{self, Cache, Day, Location, Reading},
};
use serde_json::json;

/// Julian day of 1 January 1970, a Thursday: the tests' scene time is the Unix epoch.
const EPOCH_DAY: i32 = 2_440_588;

fn place() -> Location {
    Location {
        name: "Leeds".into(),
        region: String::new(),
        country: String::new(),
        latitude: 53.8,
        longitude: -1.55,
    }
}

fn week() -> Vec<Day> {
    (0..7)
        .map(|offset| Day {
            day: EPOCH_DAY + offset,
            code: [3, 61, 61, 3, 0, 0, 3][offset as usize],
            high: [8., 9., 10., 8., 7., 6., 8.][offset as usize],
            wind: None,
        })
        .collect()
}

fn forecast(days: Vec<Day>) -> State {
    let mut state = super::ready();
    state.preferences.weather_style = WeatherStyle::Forecast;
    state.preferences.weather_position = WidgetPosition { column: 4, row: 0 };
    state.preferences.weather_location = Some(place());
    state.weather.cache = Some(Cache {
        key: place().key(),
        updated_at: crate::state::unix_now() as i64,
        reading: Reading {
            temperature: 7.2,
            code: 3,
            is_day: false,
        },
        days,
    });
    state
}

fn texts(state: &State) -> Vec<(String, Rect)> {
    scene(state)
        .draw
        .into_iter()
        .filter_map(|draw| match draw {
            Draw::Text(label, rect, ..) => Some((label, rect)),
            _ => None,
        })
        .collect()
}

#[test]
fn daily_forecast_is_read_by_date_and_unreadable_days_are_dropped() {
    let days = weather::parse_days(&json!({
        "current": {"temperature_2m": 7.2, "weather_code": 3, "is_day": 0},
        "daily": {
            "time": ["2026-11-29", "2026-11-30", "nonsense", "2026-12-02", "2026-12-03"],
            "weather_code": [3, 61, 2, 150, 0],
            "temperature_2m_max": [8.1, 9.4, 7.0, 6.0, 500.0]
        }
    }));
    let start = time::Date::from_calendar_date(2026, time::Month::November, 29)
        .unwrap()
        .to_julian_day();
    assert_eq!(
        days,
        vec![
            Day {
                day: start,
                code: 3,
                high: 8.1,
                wind: None
            },
            Day {
                day: start + 1,
                code: 61,
                high: 9.4,
                wind: None
            },
        ]
    );
    assert!(weather::parse_days(&json!({"current": {}})).is_empty());
}

#[test]
fn caches_from_before_the_forecast_still_load() {
    let cache: Cache = serde_json::from_value(json!({
        "key": "53.8000,-1.5500",
        "updated_at": 1000,
        "reading": {"temperature": 7.2, "code": 3, "is_day": false}
    }))
    .unwrap();
    assert!(cache.days.is_empty());
}

#[test]
fn the_days_that_came_with_a_reading_are_cached_and_persisted() {
    let mut weather = weather::Weather::default();
    let mut preferences = Preferences {
        weather_location: Some(place()),
        weather_style: WeatherStyle::Forecast,
        ..Preferences::default()
    };
    preferences.show_weather = true;
    let (command, _) = weather.sync(&preferences, true, 5000);
    let Some(weather::Command::Forecast { id, .. }) = command else {
        panic!("A forecast is requested");
    };
    let reading = Reading {
        temperature: 7.2,
        code: 3,
        is_day: false,
    };
    let (_, persist) =
        weather.accept_forecast_with_days(id, &place().key(), Ok(reading), week(), 5000);
    let Some(weather::Command::Persist(cache)) = persist else {
        panic!("The reading is persisted");
    };
    assert_eq!(cache.days, week());
    assert_eq!(weather.days(&place()), week().as_slice());
}

#[test]
fn a_fresh_cache_without_days_is_refetched_only_for_the_forecast_style() {
    let cache = Cache {
        key: place().key(),
        updated_at: 1000,
        reading: Reading {
            temperature: 7.2,
            code: 3,
            is_day: false,
        },
        days: Vec::new(),
    };
    for (style, fetches) in [
        (WeatherStyle::OneLine, false),
        (WeatherStyle::Forecast, true),
    ] {
        let mut weather = weather::Weather::default();
        weather.cache = Some(cache.clone());
        let preferences = Preferences {
            weather_location: Some(place()),
            weather_style: style,
            ..Preferences::default()
        };
        let (command, _) = weather.sync(&preferences, true, 1060);
        assert_eq!(command.is_some(), fetches, "{style:?}");
    }
}

#[test]
fn the_capsule_shows_today_then_the_next_six_days_in_whole_degrees() {
    let state = forecast(week());
    let labels: Vec<_> = texts(&state).into_iter().map(|(label, _)| label).collect();
    // Today (Thursday) is the current reading, so the days run Friday to Wednesday.
    for expected in [
        "7°", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed", "9°", "10°", "6°",
    ] {
        assert!(labels.iter().any(|label| label == expected), "{expected}");
    }
    assert!(!labels.iter().any(|label| label == "Thu"));
    assert!(!labels.iter().any(|label| label.ends_with("°C")));
    assert!(!labels.iter().any(|label| label.contains("Leeds")));
}

#[test]
fn days_already_past_are_skipped() {
    let state = forecast(week().into_iter().skip(5).collect());
    let labels: Vec<_> = texts(&state).into_iter().map(|(label, _)| label).collect();
    assert!(labels.iter().any(|label| label == "Wed"));
    assert!(!labels.iter().any(|label| label == "Fri"));
    let stale = forecast(
        week()
            .into_iter()
            .map(|day| Day {
                day: day.day - 7,
                ..day
            })
            .collect(),
    );
    let labels: Vec<_> = texts(&stale).into_iter().map(|(label, _)| label).collect();
    assert!(labels.iter().any(|label| label == "7°"));
    assert!(!labels.iter().any(|label| label == "Fri"));
}

#[test]
fn the_capsule_is_glass_and_hugs_the_right_edge_of_a_top_right_cell() {
    let state = forecast(week());
    let glass: Vec<_> = scene(&state)
        .draw
        .into_iter()
        .filter_map(|draw| match draw {
            Draw::Glass(rect, ..) if rect.h == 72. && rect.y == 188. => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(glass.len(), 1);
    assert_eq!(glass[0].x + glass[0].w, 1836.);
    assert!(glass[0].w < 568.);
    assert_eq!(state.preferences.widget_span(HomeWidget::Weather), (2, 1));
}

#[test]
fn without_a_location_the_forecast_style_keeps_stock_setup() {
    let mut state = forecast(week());
    state.preferences.weather_location = None;
    assert!(
        controls(&state)
            .iter()
            .any(|control| control.target == Target::WeatherConfigure)
    );
    assert!(!scene(&state).draw.iter().any(|draw| matches!(draw,
        Draw::Glass(rect, ..) if rect.h == 72. && rect.y == 188.)));
}

#[test]
fn the_forecast_is_the_fourth_widget_style_and_saves_on_selection() {
    let mut state = super::ready();
    state.open(2);
    state.section = crate::state::WIDGETS_SECTION;
    state.active_weather = HomeWidget::Weather;
    state.subpage = Some(Subpage::WeatherStyle);
    state.focus = Target::Choice(2);
    state.direction(Direction::Down, &controls(&state));
    assert_eq!(state.focus, Target::Choice(3));
    assert_eq!(state.activate(), vec![Effect::Save]);
    assert_eq!(state.preferences.weather_style, WeatherStyle::Forecast);
    assert_eq!(WeatherStyle::Forecast.index(), 3);
    assert_eq!(
        serde_json::to_value(WeatherStyle::Forecast).unwrap(),
        "forecast"
    );
}

fn top_row_glass(state: &State) -> Vec<Rect> {
    scene(state)
        .draw
        .into_iter()
        .filter_map(|draw| match draw {
            Draw::Glass(rect, ..) if rect.h == 72. && rect.w > 72. => Some(rect),
            _ => None,
        })
        .collect()
}

#[test]
fn with_the_glass_top_row_the_forecast_moves_up_beside_the_round_buttons() {
    let mut state = forecast(week());
    state.preferences.top_row = crate::model::TopRow::GlassButtons;
    let glass = top_row_glass(&state);
    assert_eq!(glass.len(), 1);
    assert_eq!(glass[0].y, 44.);
    // Left of the Inputs button (x 1674), with the buttons' own 18 px gap.
    assert_eq!(glass[0].x + glass[0].w, 1656.);
    assert!(glass[0].x > 1000.);
}

#[test]
fn the_classic_top_row_keeps_the_forecast_on_the_grid() {
    let glass = top_row_glass(&forecast(week()));
    assert_eq!(glass.len(), 1);
    assert_eq!(glass[0].y, 188.);
}

#[test]
fn turning_the_weather_off_hides_the_top_row_forecast() {
    let mut state = forecast(week());
    state.preferences.top_row = crate::model::TopRow::GlassButtons;
    state.preferences.show_weather = false;
    assert!(top_row_glass(&state).is_empty());
}

#[test]
fn without_a_location_the_glass_top_row_keeps_stock_setup_on_the_grid() {
    let mut state = forecast(week());
    state.preferences.top_row = crate::model::TopRow::GlassButtons;
    state.preferences.weather_location = None;
    assert!(top_row_glass(&state).is_empty());
    assert!(
        controls(&state)
            .iter()
            .any(|control| control.target == Target::WeatherConfigure)
    );
}

#[test]
fn other_weather_styles_stay_on_the_grid_with_the_glass_top_row() {
    let mut state = forecast(week());
    state.preferences.top_row = crate::model::TopRow::GlassButtons;
    state.preferences.weather_style = WeatherStyle::Standard;
    assert!(!top_row_glass(&state).iter().any(|rect| rect.y == 44.));
}

fn glass_forecast() -> State {
    let mut state = forecast(week());
    state.preferences.top_row = crate::model::TopRow::GlassButtons;
    state
}

#[test]
fn the_top_row_forecast_frees_its_grid_slot() {
    let state = glass_forecast();
    let slot = WidgetPosition { column: 4, row: 0 };
    assert!(state.preferences.widget_in_top_row(HomeWidget::Weather));
    assert_eq!(state.preferences.widget_at(slot), None);
    // Greeting is four cells wide: from column 2 it runs over the forecast's old slot.
    assert!(
        state
            .preferences
            .can_place_widget(HomeWidget::Greeting, WidgetPosition { column: 2, row: 0 })
    );
    let mut sanitized = state.preferences.clone();
    sanitized.sanitize();
    assert_eq!(sanitized.weather_position, slot);
}

#[test]
fn the_classic_top_row_keeps_the_forecast_slot_taken() {
    let state = forecast(week());
    assert!(!state.preferences.widget_in_top_row(HomeWidget::Weather));
    assert_eq!(
        state
            .preferences
            .widget_at(WidgetPosition { column: 4, row: 0 }),
        Some(HomeWidget::Weather)
    );
}

#[test]
fn without_a_reading_the_top_row_forecast_leaves_the_grid_empty() {
    let mut state = glass_forecast();
    state.weather.cache = None;
    assert!(top_row_glass(&state).is_empty());
    assert!(
        !controls(&state)
            .iter()
            .any(|control| control.target == Target::WeatherConfigure)
    );
}

#[test]
fn back_to_the_classic_top_row_the_forecast_finds_a_free_slot() {
    let mut state = glass_forecast();
    // Something else takes the freed slot while the forecast is in the top row.
    state.preferences.greeting_position = WidgetPosition { column: 2, row: 0 };
    state.preferences.sanitize();
    assert_eq!(
        state.preferences.greeting_position,
        WidgetPosition { column: 2, row: 0 }
    );
    state.preferences.top_row = crate::model::TopRow::Classic;
    state.preferences.sanitize();
    assert!(state.preferences.show_weather);
    assert!(
        state
            .preferences
            .can_place_widget(HomeWidget::Weather, state.preferences.weather_position)
    );
}

fn winds(winds: &[f64]) -> Vec<Day> {
    week()
        .into_iter()
        .zip(winds)
        .map(|(day, wind)| Day {
            wind: Some(*wind),
            ..day
        })
        .collect()
}

#[test]
fn daily_wind_is_read_when_present_and_optional_when_not() {
    let days = weather::parse_days(&json!({
        "daily": {
            "time": ["2026-11-29", "2026-11-30", "2026-12-01"],
            "weather_code": [3, 61, 2],
            "temperature_2m_max": [8.1, 9.4, 7.0],
            "wind_speed_10m_max": [31.5, null, -4.0]
        }
    }));
    let winds: Vec<_> = days.iter().map(|day| day.wind).collect();
    assert_eq!(winds, vec![Some(31.5), None, None]);
    let cache: Cache = serde_json::from_value(json!({
        "key": "53.8000,-1.5500",
        "updated_at": 1000,
        "reading": {"temperature": 7.2, "code": 3, "is_day": false},
        "days": [{"day": EPOCH_DAY, "code": 3, "high": 8.0}]
    }))
    .unwrap();
    assert_eq!(cache.days[0].wind, None);
}

#[test]
fn the_windiest_day_and_up_to_two_close_ones_are_marked() {
    // 40 tops; 36 and 35 are within 15%; 34 is too, but only three are marked.
    let marked = weather::windy_days(&winds(&[12., 40., 36., 34., 35., 20., 10.]));
    assert_eq!(marked, vec![false, true, true, false, true, false, false]);
    // A lone windy day stands alone.
    let marked = weather::windy_days(&winds(&[12., 45., 30., 25., 10., 8., 9.]));
    assert_eq!(marked.iter().filter(|m| **m).count(), 1);
    assert!(marked[1]);
}

#[test]
fn a_calm_week_marks_nothing() {
    let marked = weather::windy_days(&winds(&[12., 19.9, 15., 18., 10., 8., 9.]));
    assert!(!marked.contains(&true));
    assert!(!weather::windy_days(&week()).contains(&true));
    assert!(weather::windy_days(&[]).is_empty());
}

#[test]
fn windy_days_carry_a_small_wind_mark_in_the_capsule() {
    let wind = |state: &State| {
        scene(state)
            .draw
            .into_iter()
            .filter(|draw| {
                matches!(draw,
                Draw::TintedImage(path, ..) if path.ends_with("ui-icons/wind.lvec"))
            })
            .count()
    };
    // Today (the first day) is not on show, so its gale does not count.
    let state = forecast(winds(&[90., 12., 40., 36., 15., 10., 38.]));
    assert_eq!(wind(&state), 3);
    assert_eq!(wind(&forecast(winds(&[90., 12., 15., 10., 9., 8., 7.]))), 0);
    assert_eq!(wind(&forecast(week())), 0);
}
