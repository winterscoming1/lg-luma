use super::*;
use serde_json::json;

fn date(y: i32, m: u8, d: u8) -> Date {
    Date::from_calendar_date(y, Month::try_from(m).unwrap(), d).unwrap()
}
fn at(y: i32, m: u8, d: u8, h: u8, min: u8) -> OffsetDateTime {
    date(y, m, d).with_hms(h, min, 0).unwrap().assume_utc()
}
const UTC: UtcOffset = UtcOffset::UTC;

fn today() -> Date {
    date(2026, 12, 7)
}

#[test]
fn config_needs_an_http_address_a_token_and_a_calendar_entity() {
    let good = Config::parse(
        br#"{"url": " http://192.168.1.21:8123/ ", "token": "abc.def", "entity": "calendar.family_life"}"#,
    )
    .unwrap();
    assert_eq!(good.url, "http://192.168.1.21:8123");
    assert_eq!(good.token, "abc.def");
    for bad in [
        r#"{"url": "ftp://192.168.1.21", "token": "t", "entity": "calendar.a"}"#,
        r#"{"url": "http://192.168.1.21/x?y", "token": "t", "entity": "calendar.a"}"#,
        r#"{"url": "http://192.168.1.21", "token": "", "entity": "calendar.a"}"#,
        r#"{"url": "http://192.168.1.21", "token": "a b", "entity": "calendar.a"}"#,
        r#"{"url": "http://192.168.1.21", "token": "t", "entity": "sensor.a"}"#,
        r#"{"url": "http://192.168.1.21", "token": "t", "entity": "calendar.../x"}"#,
        r#"{"url": "http://192.168.1.21", "token": "t"}"#,
        "not json",
    ] {
        assert_eq!(Config::parse(bad.as_bytes()), None, "{bad}");
    }
}

#[test]
fn events_are_grouped_by_local_day_with_all_day_first() {
    let value = json!([
        {"summary": "Swimming", "start": {"dateTime": "2026-12-07T18:00:00+00:00"}, "end": {"dateTime": "2026-12-07T19:00:00+00:00"}},
        {"summary": "Bins", "start": {"date": "2026-12-07"}, "end": {"date": "2026-12-08"}},
        {"summary": "  Dentist\n ", "start": {"dateTime": "2026-12-09T09:30:00Z"}, "end": {"dateTime": "2026-12-09T10:00:00Z"}},
        {"summary": "Breakfast", "start": {"dateTime": "2026-12-07T08:00:00+00:00"}, "end": {"dateTime": "2026-12-07T09:00:00+00:00"}},
    ]);
    let events = parse_events(&value, UTC, today()).unwrap();
    let titles: Vec<_> = events.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["Bins", "Breakfast", "Swimming", "Dentist"]);
    assert_eq!(events[0].start, None);
    assert_eq!(events[0].end, None);
    assert_eq!(events[3].day, date(2026, 12, 9));
    assert_eq!(events[3].start, Some(at(2026, 12, 9, 9, 30)));
}

#[test]
fn times_are_shown_in_the_tvs_time_zone() {
    let value = json!([
        {"summary": "Late", "start": {"dateTime": "2026-12-07T23:30:00+00:00"}, "end": {"dateTime": "2026-12-08T00:30:00+00:00"}},
    ]);
    let events = parse_events(&value, UtcOffset::from_hms(1, 0, 0).unwrap(), today()).unwrap();
    assert_eq!(events[0].day, date(2026, 12, 8));
    assert_eq!(events[0].start.unwrap().hour(), 0);
}

#[test]
fn events_under_way_since_before_today_are_listed_today_without_a_time() {
    let value = json!([
        {"summary": "Holiday", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-10"}},
        {"summary": "Over", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-07"}},
        {"summary": "Overnight", "start": {"dateTime": "2026-12-06T22:00:00Z"}, "end": {"dateTime": "2026-12-07T02:00:00Z"}},
        {"summary": "Yesterday", "start": {"dateTime": "2026-12-06T10:00:00Z"}, "end": {"dateTime": "2026-12-06T11:00:00Z"}},
    ]);
    let events = parse_events(&value, UTC, today()).unwrap();
    let titles: Vec<_> = events.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["Holiday", "Overnight"]);
    assert!(events.iter().all(|e| e.day == today() && e.start.is_none()));
    assert_eq!(events[1].end, Some(at(2026, 12, 7, 2, 0)));
}

#[test]
fn untitled_or_unreadable_entries_are_skipped_and_long_titles_capped() {
    let long = "x".repeat(500);
    let value = json!([
        {"summary": "", "start": {"date": "2026-12-07"}},
        {"summary": "No start"},
        {"summary": "Bad date", "start": {"date": "2026-13-40"}},
        {"summary": long, "start": {"date": "2026-12-08"}},
    ]);
    let events = parse_events(&value, UTC, today()).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].title.chars().count(), TITLE_LIMIT);
    assert_eq!(parse_events(&json!({"message": "x"}), UTC, today()), None);
}

#[test]
fn the_widget_is_off_by_default_and_sits_top_right_as_two_by_two() {
    let preferences = Preferences::default();
    assert!(!preferences.calendar.enabled);
    assert_eq!(HomeWidget::Calendar.span(), (2, 2));
    assert_eq!(
        preferences.widget_position(HomeWidget::Calendar),
        WidgetPosition { column: 4, row: 0 }
    );
    assert!(preferences.widgets().contains(&HomeWidget::Calendar));
    assert!(!HomeWidget::ALL.contains(&HomeWidget::Calendar));
    assert!(HomeWidget::CATALOG.contains(&HomeWidget::Calendar));
    assert_eq!(
        preferences.available_widget(HomeWidget::Calendar),
        Some(HomeWidget::Calendar)
    );
}

#[test]
fn preferences_keep_the_calendar_but_never_its_token() {
    let mut preferences = Preferences::default();
    preferences.set_widget_present(HomeWidget::Calendar, true);
    let saved = serde_json::to_string(&preferences).unwrap();
    assert!(saved.contains("\"calendar\":{\"enabled\":true"));
    assert!(!saved.contains("token"));
    let loaded: Preferences = serde_json::from_str(&saved).unwrap();
    assert!(loaded.calendar.enabled);
    let broken: Preferences = serde_json::from_str(r#"{"calendar": 5}"#).unwrap();
    assert!(!broken.calendar.enabled);
}

#[test]
fn a_reply_updates_the_card_and_a_failure_keeps_a_recent_list() {
    let (sender, jobs) = mpsc::sync_channel(1);
    let (results, receiver) = mpsc::sync_channel(1);
    let service = Service {
        sender: Some(sender),
        receiver,
    };
    let mut preferences = Preferences::default();
    preferences.calendar.enabled = true;
    let mut calendar = Calendar::default();
    let now = at(2026, 12, 7, 12, 0);
    assert!(!calendar.tick(&service, &preferences, Page::Settings, true, now));
    assert!(jobs.try_recv().is_err());
    calendar.tick(&service, &preferences, Page::Home, true, now);
    assert_eq!(jobs.try_recv().unwrap().today, today());
    let event = Event {
        title: "Bins".into(),
        day: today(),
        start: None,
        end: None,
    };
    results.send(Ok(vec![event.clone()])).unwrap();
    assert!(calendar.tick(&service, &preferences, Page::Home, true, now));
    assert_eq!(calendar.events, Some(vec![event.clone()]));
    // Not due again until the refresh interval has passed.
    calendar.tick(&service, &preferences, Page::Home, true, now);
    assert!(jobs.try_recv().is_err());
    let later = now + time::Duration::seconds(REFRESH);
    calendar.tick(&service, &preferences, Page::Home, true, later);
    jobs.try_recv().unwrap();
    results.send(Err(Problem::Unavailable)).unwrap();
    calendar.tick(&service, &preferences, Page::Home, true, later);
    assert_eq!(calendar.events, Some(vec![event]));
    let much_later = later + time::Duration::seconds(STALE + 1);
    calendar.tick(&service, &preferences, Page::Home, true, much_later);
    jobs.try_recv().unwrap();
    results.send(Err(Problem::Unavailable)).unwrap();
    calendar.tick(&service, &preferences, Page::Home, true, much_later);
    assert_eq!(calendar.events, None);
    assert!(!calendar.not_set_up);
}

#[test]
fn a_missing_file_says_not_set_up() {
    let directory = std::env::temp_dir().join(format!("lumen-calendar-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let preferences = directory.join("preferences.json");
    let agent = ureq::Agent::new_with_defaults();
    let job = Job {
        offset: UTC,
        today: today(),
    };
    assert_eq!(
        fetch(&agent, &config_path(&preferences), &job),
        Err(Problem::NotSetUp)
    );
    std::fs::write(config_path(&preferences), b"{\"url\": \"nope\"}").unwrap();
    assert_eq!(
        fetch(&agent, &config_path(&preferences), &job),
        Err(Problem::NotSetUp)
    );
    std::fs::remove_dir_all(directory).unwrap();
}
