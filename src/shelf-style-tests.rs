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

#[test]
fn custom_artwork_follows_brand_then_name_and_others_keep_stock() {
    use crate::model::App;
    use crate::view::shelf_artwork;
    assert_eq!(
        shelf_artwork(&App::new("youtube.leanback.v4", "YouTube AdFree")),
        Some("shelf-youtube")
    );
    assert_eq!(
        shelf_artwork(&App::new("org.jellyfin.webos", "Jellyfin")),
        Some("shelf-jellyfin")
    );
    assert_eq!(
        shelf_artwork(&App::new("bbc.iplayer.3.0", "BBC iPlayer")),
        Some("shelf-bbc-iplayer")
    );
    assert_eq!(
        shelf_artwork(&App::new("com.disney.disneyplus-prod", "Disney+")),
        Some("shelf-disney-plus")
    );
    assert_eq!(
        shelf_artwork(&App::new("app.immich.webos", "Immich")),
        Some("shelf-immich")
    );
    let mut fire = App::new("com.webos.app.hdmi1", "Fire Stick");
    fire.brand = crate::model::INPUT_BRAND.into();
    assert_eq!(shelf_artwork(&fire), Some("shelf-fire-tv"));
    assert_eq!(
        shelf_artwork(&App::new("com.webos.app.livetv", "Live TV")),
        Some("shelf-live-tv")
    );
    assert_eq!(shelf_artwork(&App::new("netflix", "Netflix")), None);
}

#[test]
fn icons_shelf_draws_custom_artwork_tinted_white_and_cards_do_not() {
    let artwork = |state: &State| {
        scene(state)
            .draw
            .iter()
            .any(|d| matches!(d, Draw::TintedImage(path, ..) if path.contains("ui-icons/shelf-")))
    };
    let mut icons = home(ShelfStyle::Icons);
    let mut cards = home(ShelfStyle::Cards);
    for state in [&mut icons, &mut cards] {
        let first = state.dock_apps()[0].id.clone();
        if let Some(app) = state.inventory.apps.iter_mut().find(|app| app.id == first) {
            app.brand = "youtube".into();
        }
    }
    assert!(artwork(&icons));
    assert!(!artwork(&cards));
}

fn with_favorites(style: ShelfStyle, count: usize) -> State {
    let mut state = home(style);
    let ids: Vec<String> = state
        .inventory
        .apps
        .iter()
        .take(count)
        .map(|app| app.id.clone())
        .collect();
    state.preferences.favorites = Some(ids);
    state.focus = Target::App(state.dock_apps()[0].id.clone());
    state
}

#[test]
fn seven_favourites_on_the_icons_shelf_sit_across_at_once() {
    use crate::state::{HOME_STRIP_LEFT, HOME_STRIP_RIGHT, SHELF_SEVEN_WIDTH};
    let mut state = with_favorites(ShelfStyle::Icons, 7);
    let slots = dock_controls(&state);
    assert_eq!(slots.len(), 7);
    for (_, [x, _, w, _]) in &slots {
        assert!((w - SHELF_SEVEN_WIDTH).abs() < 0.01);
        assert!(*x >= HOME_STRIP_LEFT - 0.01 && x + w <= HOME_STRIP_RIGHT + 0.01);
    }
    state.scroll_favorites(1000.);
    assert_eq!(state.home_scroll, 0.);
    // The remote walks all seven with no scrolling.
    for _ in 0..6 {
        state.direction(Direction::Right, &controls(&state));
    }
    assert_eq!(state.focus, slots[6].0);
    assert_eq!(state.home_scroll, 0.);
}

#[test]
fn other_counts_and_the_cards_shelf_keep_stocks_slots() {
    use crate::state::{HOME_TILE_WIDTH, SHELF_SEVEN_WIDTH};
    for (style, count) in [
        (ShelfStyle::Icons, 6),
        (ShelfStyle::Icons, 8),
        (ShelfStyle::Cards, 7),
    ] {
        let state = with_favorites(style, count);
        let width = dock_controls(&state)[0].1[2];
        assert_eq!(width, HOME_TILE_WIDTH, "{style:?} with {count}");
        assert_ne!(width, SHELF_SEVEN_WIDTH);
    }
    let mut eight = with_favorites(ShelfStyle::Icons, 8);
    eight.scroll_favorites(1000.);
    assert!(eight.home_scroll > 0.);
}

#[test]
fn seven_across_keeps_the_artwork_size_and_the_lozenge_inside_its_slot() {
    let six = with_favorites(ShelfStyle::Icons, 6);
    let seven = with_favorites(ShelfStyle::Icons, 7);
    let lozenge = |state: &State| {
        scene(state)
            .draw
            .into_iter()
            .find_map(|draw| match draw {
                Draw::Glass(rect, ..) if rect.y > 800. && rect.w < 300. => Some(rect),
                _ => None,
            })
            .expect("focused lozenge")
    };
    let (six_lozenge, seven_lozenge) = (lozenge(&six), lozenge(&seven));
    assert_eq!(six_lozenge.w, seven_lozenge.w);
    let slot = dock_controls(&seven)[0].1;
    assert!(seven_lozenge.x >= slot[0] && seven_lozenge.x + seven_lozenge.w <= slot[0] + slot[2]);
}

#[test]
fn spotify_gets_white_custom_artwork() {
    use crate::model::App;
    use crate::view::shelf_artwork;
    let spotify = App::new("spotify-beehive", "Spotify - Music and Podcasts");
    assert_eq!(spotify.brand, "spotify");
    assert_eq!(shelf_artwork(&spotify), Some("shelf-spotify"));
}

#[test]
fn spotify_is_shown_by_its_short_name_and_other_apps_keep_theirs() {
    use crate::model::App;
    let mut state = super::ready();
    let mut inventory = state.inventory.clone();
    inventory.apps.retain(|app| app.brand != "spotify");
    inventory
        .apps
        .push(App::new("spotify-beehive", "Spotify - Music and Podcasts"));
    inventory
        .apps
        .push(App::new("com.example.long", "Spotify - Music and Podcasts"));
    state.set_inventory(inventory, None);
    let title = |id: &str| {
        state
            .inventory
            .apps
            .iter()
            .find(|app| app.id == id)
            .map(|app| app.title.clone())
    };
    assert_eq!(title("spotify-beehive").as_deref(), Some("Spotify"));
    // Matched by the app, not its title.
    assert_eq!(
        title("com.example.long").as_deref(),
        Some("Spotify - Music and Podcasts")
    );
    assert_eq!(title("netflix").as_deref(), Some("Netflix"));
}
