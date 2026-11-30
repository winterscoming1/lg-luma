use super::*;
use crate::model::ShelfStyle;
use crate::renderer::Draw;
use crate::state::{Rect, SHELF_STYLE_SETTING};

fn home(style: ShelfStyle) -> State {
    let mut state = super::ready();
    state.preferences.shelf_style = style;
    state.focus = Target::App(state.dock_apps()[0].id.clone());
    state
}

/// Stock's focus ring: the bright 3.2 px border around the focused card.
fn has_ring(draw: &[Draw]) -> bool {
    draw.iter()
        .any(|d| matches!(d, Draw::Shape(_, _, width, color) if *width == 3.2 && color[3] == 1.))
}

fn dock_controls(state: &State) -> Vec<(Target, [f32; 4])> {
    scene(state)
        .controls
        .into_iter()
        .filter(|control| matches!(control.target, Target::App(_)))
        .map(|control| {
            let r = control.rect;
            (control.target, [r.x, r.y, r.w, r.h])
        })
        .collect()
}

#[test]
fn cards_are_the_default_and_the_choice_round_trips() {
    assert_eq!(Preferences::default().shelf_style, ShelfStyle::Cards);
    let saved: Preferences = serde_json::from_str(r#"{"shelf_style":"icons"}"#).unwrap();
    assert_eq!(saved.shelf_style, ShelfStyle::Icons);
    let older: Preferences = serde_json::from_str("{}").unwrap();
    assert_eq!(older.shelf_style, ShelfStyle::Cards);
    assert_eq!(serde_json::to_value(ShelfStyle::Icons).unwrap(), "icons");
}

#[test]
fn the_general_row_toggles_between_cards_and_icons_and_saves() {
    let mut state = super::ready();
    state.focus = Target::Setting(SHELF_STYLE_SETTING);
    assert_eq!(state.activate(), vec![Effect::Save]);
    assert_eq!(state.preferences.shelf_style, ShelfStyle::Icons);
    assert_eq!(state.activate(), vec![Effect::Save]);
    assert_eq!(state.preferences.shelf_style, ShelfStyle::Cards);
}

#[test]
fn cards_keep_stocks_focus_ring_and_draw_no_names() {
    let state = home(ShelfStyle::Cards);
    let draw = scene(&state).draw;
    assert!(has_ring(&draw));
    let title = &state.dock_apps()[1].title;
    assert!(
        !draw
            .iter()
            .any(|d| matches!(d, Draw::Text(text, ..) if text == title))
    );
}

#[test]
fn icons_draw_names_below_smaller_artwork_and_a_glass_lozenge_not_a_ring() {
    let state = home(ShelfStyle::Icons);
    let draw = scene(&state).draw;
    assert!(!has_ring(&draw));
    let (_, [x, y, w, h]) = dock_controls(&state)[0].clone();
    let slot = Rect::new(x, y, w, h);
    for app in state.dock_apps().iter().take(crate::state::HOME_DOCK_SLOTS) {
        let name = draw.iter().find_map(|d| match d {
            Draw::Text(text, rect, ..) if *text == app.title => Some(*rect),
            _ => None,
        });
        let name = name.unwrap_or_else(|| panic!("{} has no name", app.title));
        assert!(name.y > slot.y + slot.h * 0.7 && name.y + name.h <= slot.y + slot.h + 4.);
    }
    // One glass lozenge, inside the shelf's padding, around the focused app.
    let lozenges: Vec<_> = draw
        .iter()
        .filter_map(|d| match d {
            Draw::Glass(rect, ..) if rect.w < slot.w + 40. && rect.y >= slot.y - 24. => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(lozenges.len(), 1);
    assert!(
        lozenges[0].x >= slot.x - 24. && lozenges[0].x + lozenges[0].w <= slot.x + slot.w + 24.
    );
}

#[test]
fn icons_keep_stocks_slots_hit_targets_and_navigation() {
    assert_eq!(
        dock_controls(&home(ShelfStyle::Cards)),
        dock_controls(&home(ShelfStyle::Icons))
    );
    let mut state = home(ShelfStyle::Icons);
    let second = state.dock_apps()[1].id.clone();
    let controls = scene(&state).controls;
    state.direction(crate::state::Direction::Right, &controls);
    assert_eq!(state.focus, Target::App(second));
}
