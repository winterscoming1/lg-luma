use super::*;
use crate::model::{DateFormat, TopRow};
use crate::state::Subpage;

fn glass() -> State {
    let mut state = super::ready();
    state.preferences.top_row = TopRow::GlassButtons;
    state
}

#[test]
fn classic_is_the_default_and_the_choice_round_trips() {
    assert_eq!(Preferences::default().top_row, TopRow::Classic);
    let saved: Preferences = serde_json::from_str(r#"{"top_row":"glass_buttons"}"#).unwrap();
    assert_eq!(saved.top_row, TopRow::GlassButtons);
    assert_eq!(
        serde_json::to_value(TopRow::GlassButtons).unwrap(),
        "glass_buttons"
    );
}

#[test]
fn glass_buttons_replace_the_input_pills_with_one_inputs_button() {
    let state = glass();
    let targets: Vec<_> = controls(&state)
        .into_iter()
        .map(|control| control.target)
        .collect();
    assert!(targets.contains(&Target::InputsMenu));
    assert!(targets.contains(&Target::SettingsMenu));
    assert!(
        !targets
            .iter()
            .any(|target| matches!(target, Target::Input(_)))
    );
}

#[test]
fn classic_keeps_the_input_pills() {
    let state = super::ready();
    let targets: Vec<_> = controls(&state)
        .into_iter()
        .map(|control| control.target)
        .collect();
    assert!(
        targets
            .iter()
            .any(|target| matches!(target, Target::Input(_)))
    );
    assert!(!targets.contains(&Target::InputsMenu));
}

#[test]
fn the_remote_moves_between_the_two_buttons_and_inputs_opens_the_menu() {
    let mut state = glass();
    state.focus = Target::InputsMenu;
    state.direction(Direction::Right, &controls(&state));
    assert_eq!(state.focus, Target::SettingsMenu);
    state.direction(Direction::Right, &controls(&state));
    assert_eq!(state.focus, Target::SettingsMenu);
    state.direction(Direction::Left, &controls(&state));
    assert_eq!(state.focus, Target::InputsMenu);
    state.activate();
    assert!(matches!(state.overlay, Some(crate::state::Overlay::Inputs)));
    assert!(matches!(state.focus, Target::Input(_)));
    state.back();
    assert!(state.overlay.is_none());
    assert_eq!(state.focus, Target::InputsMenu);
}

#[test]
fn the_inputs_menu_opens_under_its_button() {
    let mut state = glass();
    state.focus = Target::InputsMenu;
    state.activate();
    let scene = scene(&state);
    let menu = scene.modal.expect("The inputs menu is modal");
    assert!(menu.x + menu.w <= 1836.);
    assert!(menu.x > 960.);
}

#[test]
fn top_row_is_chosen_under_clock_settings() {
    let mut state = super::ready();
    state.open(2);
    state.section = 0;
    state.subpage = Some(Subpage::Clock);
    state.focus = Target::ClockTimeFormat;
    state.direction(Direction::Down, &controls(&state));
    assert_eq!(state.focus, Target::ClockTopRow);
    state.activate();
    assert_eq!(state.subpage, Some(Subpage::TopRow));
    assert_eq!(state.focus, Target::Choice(0));
    state.direction(Direction::Down, &controls(&state));
    assert_eq!(state.activate(), vec![Effect::Save]);
    assert_eq!(state.preferences.top_row, TopRow::GlassButtons);
    assert_eq!(state.subpage, Some(Subpage::Clock));
    assert_eq!(state.focus, Target::ClockTopRow);
}

#[test]
fn weekday_day_month_reads_in_british_order_in_english() {
    // Sunday 29 November 2026, 20:41 UTC.
    let now = time::OffsetDateTime::from_unix_timestamp(1795984860).unwrap();
    assert_eq!(
        DateFormat::WeekdayDayMonth.format(crate::i18n::Language::En, now),
        "Sunday, 29 November"
    );
    assert_eq!(
        DateFormat::WeekdayDayMonth.format(crate::i18n::Language::De, now),
        crate::i18n::Language::De.date(now)
    );
}
