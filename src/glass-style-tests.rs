use super::*;
use crate::model::GlassStyle;
use crate::renderer::Draw;
use crate::state::GLASS_STYLE_SETTING;

fn clear() -> State {
    let mut state = super::ready();
    state.preferences.glass_style = GlassStyle::Clear;
    state
}

/// The full-screen wallpaper image and the draw straight after it.
fn wallpaper_and_next(state: &State) -> (String, Option<Draw>) {
    let draw = scene(state).draw;
    let path = match &draw[0] {
        Draw::Image(path, ..) => path.clone(),
        _ => panic!("the wallpaper is drawn first"),
    };
    (path, draw.get(1).cloned())
}

fn light_shading(draw: &Option<Draw>) -> bool {
    matches!(draw, Some(Draw::RoundedGradient(rect, radius, ..))
        if rect.w == 1920. && rect.h == 1080. && *radius == 0.)
}

#[test]
fn smoked_is_the_default_and_the_choice_round_trips() {
    assert_eq!(Preferences::default().glass_style, GlassStyle::Smoked);
    let saved: Preferences = serde_json::from_str(r#"{"glass_style":"clear"}"#).unwrap();
    assert_eq!(saved.glass_style, GlassStyle::Clear);
    let older: Preferences = serde_json::from_str("{}").unwrap();
    assert_eq!(older.glass_style, GlassStyle::Smoked);
    assert_eq!(serde_json::to_value(GlassStyle::Clear).unwrap(), "clear");
}

#[test]
fn the_general_row_toggles_between_smoked_and_clear_and_saves() {
    let mut state = super::ready();
    state.focus = Target::Setting(GLASS_STYLE_SETTING);
    assert_eq!(state.activate(), vec![Effect::Save]);
    assert_eq!(state.preferences.glass_style, GlassStyle::Clear);
    assert_eq!(state.activate(), vec![Effect::Save]);
    assert_eq!(state.preferences.glass_style, GlassStyle::Smoked);
}

#[test]
fn smoked_glass_keeps_stocks_shaded_wallpaper_with_nothing_added() {
    let (path, next) = wallpaper_and_next(&super::ready());
    assert!(!path.ends_with("-plain.jpg"), "{path}");
    assert!(!light_shading(&next));
}

#[test]
fn clear_glass_draws_the_plain_photo_under_a_light_full_screen_shading() {
    let (path, next) = wallpaper_and_next(&clear());
    assert!(path.ends_with("-plain.jpg"), "{path}");
    // Straight after the wallpaper, so the renderer folds it into the wallpaper draw.
    assert!(light_shading(&next));
    let Some(Draw::RoundedGradient(_, _, top, bottom)) = next else {
        unreachable!()
    };
    // Lighter than the gradient baked into stock's shaded wallpapers.
    assert!(top[3] < 0.3 && bottom[3] < 0.5);
}

#[test]
fn clear_glass_with_the_gradient_off_shows_the_photo_unshaded() {
    let mut state = clear();
    state.preferences.wallpaper_gradient = false;
    let (path, next) = wallpaper_and_next(&state);
    assert!(path.ends_with("-plain.jpg"), "{path}");
    assert!(!light_shading(&next));
}
