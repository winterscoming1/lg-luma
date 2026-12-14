use super::*;

fn date(y: i32, m: u8, d: u8) -> Date {
    Date::from_calendar_date(y, Month::try_from(m).unwrap(), d).unwrap()
}
fn at(y: i32, m: u8, d: u8, h: u8, min: u8) -> OffsetDateTime {
    date(y, m, d).with_hms(h, min, 0).unwrap().assume_utc()
}

fn today() -> Date {
    date(2026, 12, 7)
}

/// A feed wrapped around `events`, with a VTIMEZONE whose own repeat rules must be ignored.
fn feed(events: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Apple Inc.//iCloud//EN\r\n\
         BEGIN:VTIMEZONE\r\nTZID:Europe/London\r\n\
         BEGIN:DAYLIGHT\r\nDTSTART:19810329T010000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\n\
         TZOFFSETFROM:+0000\r\nTZOFFSETTO:+0100\r\nTZNAME:BST\r\nEND:DAYLIGHT\r\n\
         BEGIN:STANDARD\r\nDTSTART:19961027T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\n\
         TZOFFSETFROM:+0100\r\nTZOFFSETTO:+0000\r\nTZNAME:GMT\r\nEND:STANDARD\r\n\
         END:VTIMEZONE\r\n{}END:VCALENDAR\r\n",
        events.replace('\n', "\r\n")
    )
}

type Listed<'a> = (Date, Option<(u8, u8)>, &'a str);

fn titles(events: &[Event]) -> Vec<Listed<'_>> {
    events
        .iter()
        .map(|e| {
            (
                e.day,
                e.start.map(|s| (s.hour(), s.minute())),
                e.title.as_str(),
            )
        })
        .collect()
}

#[test]
fn config_needs_an_https_or_webcal_link() {
    let good =
        Config::parse(br#"{"url": " webcal://p123-caldav.icloud.com/published/2/AbC_d-9 "}"#)
            .unwrap();
    assert_eq!(
        good.url,
        "https://p123-caldav.icloud.com/published/2/AbC_d-9"
    );
    let same = Config::parse(br#"{"url": "https://p123-caldav.icloud.com/published/2/x"}"#);
    assert_eq!(
        same.unwrap().url,
        "https://p123-caldav.icloud.com/published/2/x"
    );
    for bad in [
        r#"{"url": "http://p123-caldav.icloud.com/published/2/x"}"#,
        r#"{"url": "ftp://p123-caldav.icloud.com/x"}"#,
        r#"{"url": "https:///published"}"#,
        r#"{"url": "https://a b/x"}"#,
        r#"{"url": "https://host@evil/x"}"#,
        r#"{"url": "http://192.168.1.21:8123", "token": "t", "entity": "calendar.a"}"#,
        r#"{"link": "https://x/y"}"#,
        "not json",
    ] {
        assert_eq!(Config::parse(bad.as_bytes()), None, "{bad}");
    }
}

#[test]
fn events_are_grouped_by_uk_day_with_all_day_first() {
    let text = feed(
        "BEGIN:VEVENT\nUID:1\nSUMMARY:Swimming\nDTSTART;TZID=Europe/London:20261207T180000\n\
         DTEND;TZID=Europe/London:20261207T190000\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:2\nSUMMARY:Bins\nDTSTART;VALUE=DATE:20261207\nDTEND;VALUE=DATE:20261208\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:3\nSUMMARY:  Dentist\\n \nDTSTART:20261209T093000Z\nDTEND:20261209T100000Z\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:4\nSUMMARY:Breakfast\nDTSTART;TZID=Europe/London:20261207T080000\n\
         DTEND;TZID=Europe/London:20261207T090000\nEND:VEVENT\n",
    );
    let events = parse_feed(&text, today()).unwrap();
    assert_eq!(
        titles(&events),
        [
            (today(), None, "Bins"),
            (today(), Some((8, 0)), "Breakfast"),
            (today(), Some((18, 0)), "Swimming"),
            (date(2026, 12, 9), Some((9, 30)), "Dentist"),
        ]
    );
    assert_eq!(events[0].end, None);
    assert_eq!(events[3].start, Some(at(2026, 12, 9, 9, 30)));
}

#[test]
fn foreign_time_zones_are_shown_in_uk_time() {
    let text = feed(
        "BEGIN:VEVENT\nUID:p\nSUMMARY:Paris\nDTSTART;TZID=Europe/Paris:20261208T100000\n\
         DTEND;TZID=Europe/London:20261208T100000\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:l\nSUMMARY:Lisbon\nDTSTART;TZID=Europe/Lisbon:20261208T120000\n\
         DTEND;TZID=Europe/Lisbon:20261208T130000\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:late\nSUMMARY:Late Paris\nDTSTART;TZID=\"Europe/Paris\":20261210T003000\n\
         DTEND;TZID=Europe/Paris:20261210T013000\nEND:VEVENT\n",
    );
    let events = parse_feed(&text, today()).unwrap();
    assert_eq!(
        titles(&events),
        [
            (date(2026, 12, 8), Some((9, 0)), "Paris"),
            (date(2026, 12, 8), Some((12, 0)), "Lisbon"),
            // Half past midnight in Paris is still the evening before in the UK.
            (date(2026, 12, 9), Some((23, 30)), "Late Paris"),
        ]
    );
}

#[test]
fn summer_times_carry_the_summer_offset() {
    let text = feed(
        "BEGIN:VEVENT\nUID:s\nSUMMARY:Fete\nDTSTART;TZID=Europe/London:20270705T140000\n\
         DTEND;TZID=Europe/London:20270705T150000\nEND:VEVENT\n",
    );
    let events = parse_feed(&text, date(2027, 7, 1)).unwrap();
    let start = events[0].start.unwrap();
    assert_eq!((start.hour(), start.offset().whole_hours()), (14, 1));
    assert_eq!(start, at(2027, 7, 5, 13, 0));
}

#[test]
fn weekly_repeats_skip_exdates_and_list_moved_showings_once() {
    let text = feed(
        "BEGIN:VEVENT\nUID:swim\nSUMMARY:Swimming\nDTSTART;TZID=Europe/London:20250106T170000\n\
         DTEND;TZID=Europe/London:20250106T180000\nRRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20271231T235959Z\n\
         EXDATE;TZID=Europe/London:20261214T170000\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:swim\nSUMMARY:Swimming (moved)\nRECURRENCE-ID;TZID=Europe/London:20261207T170000\n\
         DTSTART;TZID=Europe/London:20261208T160000\nDTEND;TZID=Europe/London:20261208T170000\nEND:VEVENT\n",
    );
    let events = parse_feed(&text, today()).unwrap();
    // Mon 7 Dec moved to Tue 8, Mon 14 skipped; the fortnight ends on Sun 20 Dec.
    assert_eq!(
        titles(&events),
        [(date(2026, 12, 8), Some((16, 0)), "Swimming (moved)")]
    );
    // From Mon 14 Dec: that day is skipped, and the fortnight ends on Sun 27 Dec.
    let next = parse_feed(&text, date(2026, 12, 14)).unwrap();
    assert_eq!(
        titles(&next),
        [(date(2026, 12, 21), Some((17, 0)), "Swimming")]
    );
}

#[test]
fn repeats_keep_their_uk_clock_time_across_the_clock_change() {
    let text = feed(
        "BEGIN:VEVENT\nUID:club\nSUMMARY:Club\nDTSTART;TZID=Europe/London:20260105T180000\n\
         DTEND;TZID=Europe/London:20260105T190000\nRRULE:FREQ=WEEKLY;INTERVAL=1\nEND:VEVENT\n",
    );
    // Clocks go forward on Sunday 28 March 2027.
    let events = parse_feed(&text, date(2027, 3, 22)).unwrap();
    assert_eq!(
        titles(&events),
        [
            (date(2027, 3, 22), Some((18, 0)), "Club"),
            (date(2027, 3, 29), Some((18, 0)), "Club"),
        ]
    );
    assert_eq!(events[1].start.unwrap(), at(2027, 3, 29, 17, 0));
}

#[test]
fn yearly_all_day_repeats_land_on_their_date() {
    let text = feed(
        "BEGIN:VEVENT\nUID:bday\nSUMMARY:Gran's birthday\nDTSTART;VALUE=DATE:19500312\n\
         DTEND;VALUE=DATE:19500313\nRRULE:FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=12\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:xmas\nSUMMARY:Christmas\nDTSTART;VALUE=DATE:20201225\n\
         DTEND;VALUE=DATE:20201226\nRRULE:FREQ=YEARLY;UNTIL=20251225T000000Z\nEND:VEVENT\n",
    );
    let march = parse_feed(&text, date(2027, 3, 10)).unwrap();
    assert_eq!(
        titles(&march),
        [(date(2027, 3, 12), None, "Gran's birthday")]
    );
    // Christmas stopped repeating after 2025.
    assert!(parse_feed(&text, date(2026, 12, 20)).unwrap().is_empty());
}

#[test]
fn events_under_way_since_before_today_are_listed_today_without_a_time() {
    let text = feed(
        "BEGIN:VEVENT\nUID:a\nSUMMARY:Holiday\nDTSTART;VALUE=DATE:20261205\nDTEND;VALUE=DATE:20261210\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:b\nSUMMARY:Over\nDTSTART;VALUE=DATE:20261205\nDTEND;VALUE=DATE:20261207\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:c\nSUMMARY:Overnight\nDTSTART:20261206T220000Z\nDTEND:20261207T020000Z\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:d\nSUMMARY:Yesterday\nDTSTART:20261206T100000Z\nDTEND:20261206T110000Z\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:e\nSUMMARY:Weekend away\nDTSTART;VALUE=DATE:20261128\nDTEND;VALUE=DATE:20261130\n\
         RRULE:FREQ=WEEKLY\nEND:VEVENT\n",
    );
    let events = parse_feed(&text, today()).unwrap();
    assert_eq!(
        titles(&events),
        [
            (today(), None, "Holiday"),
            (today(), None, "Overnight"),
            (date(2026, 12, 12), None, "Weekend away"),
            (date(2026, 12, 19), None, "Weekend away"),
        ]
    );
    assert_eq!(events[1].end, Some(at(2026, 12, 7, 2, 0)));
}

#[test]
fn nothing_past_the_fortnight_is_listed() {
    let text = feed(
        "BEGIN:VEVENT\nUID:a\nSUMMARY:Last day\nDTSTART;VALUE=DATE:20261220\nDTEND;VALUE=DATE:20261221\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:b\nSUMMARY:Too far\nDTSTART;VALUE=DATE:20261221\nDTEND;VALUE=DATE:20261222\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:c\nSUMMARY:Late on the last day\nDTSTART;TZID=Europe/London:20261220T233000\n\
         DTEND;TZID=Europe/London:20261221T003000\nEND:VEVENT\n",
    );
    let events = parse_feed(&text, today()).unwrap();
    let names: Vec<_> = events.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(names, ["Last day", "Late on the last day"]);
}

#[test]
fn folded_escaped_cancelled_and_alarm_lines_are_read_correctly() {
    let long = "x".repeat(500);
    let text = feed(&format!(
        "BEGIN:VEVENT\nUID:a\nSUMMARY:Parents\\, evening\\; Hall\n  B\nDTSTART;VALUE=DATE:20261208\n\
         BEGIN:VALARM\nACTION:DISPLAY\nSUMMARY:Alarm text\nTRIGGER:-PT15M\nEND:VALARM\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:b\nSUMMARY:Off\nSTATUS:CANCELLED\nDTSTART;VALUE=DATE:20261208\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:c\nSUMMARY:\nDTSTART;VALUE=DATE:20261208\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:d\nSUMMARY:No start\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:e\nSUMMARY:Bad date\nDTSTART;VALUE=DATE:20261340\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:f\nSUMMARY:{long}\nDTSTART;VALUE=DATE:20261209\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:g\nSUMMARY:Odd rule\nDTSTART;VALUE=DATE:20261210\nRRULE:FREQ=SOMETIMES\nEND:VEVENT\n"
    ));
    let events = parse_feed(&text, today()).unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].title, "Parents, evening; Hall B");
    assert_eq!(events[1].title.chars().count(), TITLE_LIMIT);
    // A rule that cannot be read still shows the first date.
    assert_eq!(events[2].title, "Odd rule");
    assert_eq!(parse_feed("<html>Not found</html>", today()), None);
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
fn preferences_keep_the_calendar_but_never_its_link() {
    let mut preferences = Preferences::default();
    preferences.set_widget_present(HomeWidget::Calendar, true);
    let saved = serde_json::to_string(&preferences).unwrap();
    assert!(saved.contains("\"calendar\":{\"enabled\":true"));
    assert!(!saved.contains("url"));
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
    let job = Job { today: today() };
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
