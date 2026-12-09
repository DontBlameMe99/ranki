//! Window choices: theme, motion, math markup, and the saved window state.
//!
//! These are the `[ui]` keys of `config.toml` plus the GUI's own state file.

#![expect(
    clippy::unnecessary_wraps,
    reason = "serde field validators must return Result"
)]

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::invalid;
use crate::Id;

/// Which visual theme the review window should use.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    Dark,
    Light,
    #[default]
    System,
}

/// Markup language used for math spans typed into note fields.
///
/// LaTeX is canonical in storage. `Typst` only changes how field text is read
/// on the way in and shown on the way out.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum MathSyntax {
    #[default]
    Latex,
    Typst,
}

/// The window's own state, stored by the GUI in `ui-state.json` under the
/// cache directory.
///
/// A choice belongs here only while it has no home in `config.toml` and no
/// owner on a screen: the rail's width, and the deck the Add Card form adds
/// to. Every screen starts fresh, so a launch never opens on a query or a
/// half-typed note an older run left behind. Settings belong to
/// configuration, and an unknown key an older build wrote here is ignored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    /// Whole points, so the file carries no fraction of a pixel. Clamped to
    /// the rail's range when the window opens.
    #[serde(deserialize_with = "nav_width_field")]
    pub nav_width: Option<f32>,
    /// The deck the Add Card form adds to.
    pub add_card_deck: Option<Id>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "the [ui] keys are independent switches, each defaulting on its own"
)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiConfig {
    #[serde(deserialize_with = "theme_field")]
    pub theme: ThemeChoice,
    #[serde(deserialize_with = "font_size_field")]
    pub font_size: f32,
    #[serde(deserialize_with = "batch_size_field")]
    pub review_batch_size: usize,
    #[serde(deserialize_with = "hints_field")]
    pub show_keyboard_hints: bool,
    #[serde(default, deserialize_with = "reduced_motion_field")]
    pub reduce_motion: Option<bool>,
    #[serde(deserialize_with = "math_syntax_field")]
    pub math_syntax: MathSyntax,
    /// Paints the dark appearance on a true black page, for OLED screens.
    #[serde(default, deserialize_with = "amoled_field")]
    pub amoled: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            font_size: 16.0,
            review_batch_size: 20,
            show_keyboard_hints: true,
            reduce_motion: None,
            math_syntax: MathSyntax::Latex,
            amoled: false,
        }
    }
}

fn choice_text<'de, D>(deserializer: D, key: &str) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    match String::deserialize(deserializer) {
        Ok(value) if !value.trim().is_empty() => Ok(value),
        _ => {
            invalid(key);
            Ok(String::new())
        }
    }
}

fn theme_field<'de, D>(deserializer: D) -> Result<ThemeChoice, D::Error>
where
    D: Deserializer<'de>,
{
    let value = choice_text(deserializer, "ui.theme")?;
    match value.as_str() {
        "dark" => Ok(ThemeChoice::Dark),
        "light" => Ok(ThemeChoice::Light),
        "system" => Ok(ThemeChoice::System),
        _ => {
            invalid("ui.theme");
            Ok(ThemeChoice::System)
        }
    }
}

fn math_syntax_field<'de, D>(deserializer: D) -> Result<MathSyntax, D::Error>
where
    D: Deserializer<'de>,
{
    let value = choice_text(deserializer, "ui.math_syntax")?;
    match value.as_str() {
        "latex" => Ok(MathSyntax::Latex),
        "typst" => Ok(MathSyntax::Typst),
        _ => {
            invalid("ui.math_syntax");
            Ok(MathSyntax::Latex)
        }
    }
}

fn font_size_field<'de, D>(deserializer: D) -> Result<f32, D::Error>
where
    D: Deserializer<'de>,
{
    match f32::deserialize(deserializer) {
        Ok(value) if value.is_finite() && (8.0..=40.0).contains(&value) => {
            Ok(value)
        }
        _ => {
            invalid("ui.font_size");
            Ok(16.0)
        }
    }
}

fn batch_size_field<'de, D>(deserializer: D) -> Result<usize, D::Error>
where
    D: Deserializer<'de>,
{
    match usize::deserialize(deserializer) {
        Ok(value) if (1..=500).contains(&value) => Ok(value),
        _ => {
            invalid("ui.review_batch_size");
            Ok(20)
        }
    }
}

fn hints_field<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    bool::deserialize(deserializer).map_or_else(
        |_| {
            invalid("ui.show_keyboard_hints");
            Ok(true)
        },
        Ok,
    )
}

fn amoled_field<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    bool::deserialize(deserializer).map_or_else(
        |_| {
            invalid("ui.amoled");
            Ok(false)
        },
        Ok,
    )
}

fn reduced_motion_field<'de, D>(
    deserializer: D,
) -> Result<Option<bool>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<bool>::deserialize(deserializer).map_or_else(
        |_| {
            invalid("ui.reduce_motion");
            Ok(None)
        },
        Ok,
    )
}
/// Rounds a saved rail width to whole points, so an older or hand-written
/// file cannot bring back a fraction of a pixel.
fn nav_width_field<'de, D>(deserializer: D) -> Result<Option<f32>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<f32>::deserialize(deserializer).map_or_else(
        |_| {
            invalid("nav_width");
            Ok(None)
        },
        |width| Ok(width.map(f32::round)),
    )
}

#[cfg(test)]
mod tests {
    use super::{MathSyntax, ThemeChoice, UiConfig, UiState};
    use crate::config::Config;
    use crate::config::DataPaths;
    use crate::config::Settings;
    use crate::config::parse;

    #[test]
    fn the_window_state_rounds_the_rail_and_keeps_the_add_deck() {
        let state: UiState = serde_json::from_str(
            r#"{"nav_width":227.80078,"add_card_deck":42}"#,
        )
        .expect("ui state");
        assert_eq!(state.nav_width, Some(228.0));
        assert_eq!(state.add_card_deck, Some(42));
        let text = serde_json::to_string(&state).expect("serialize ui state");
        assert_eq!(
            serde_json::from_str::<UiState>(&text).expect("parse ui state"),
            state
        );
    }

    #[test]
    fn ui_state_defaults_when_older_or_invalid() {
        assert_eq!(
            serde_json::from_str::<UiState>("{}").expect("older ui state"),
            UiState::default()
        );
        let state: UiState =
            serde_json::from_str(r#"{"nav_width":"wide"}"#).unwrap_or_default();
        assert_eq!(state, UiState::default());
    }

    #[test]
    fn a_state_file_that_named_settings_keeps_only_the_window_state() {
        // Older builds saved the screen, the filters, the Add Card draft and
        // the settings in one file. Only the rail width still belongs to the
        // window: the settings come from `config.toml`, and every screen
        // starts fresh.
        let state: UiState = serde_json::from_str(
            r#"{"view":"browse","previous_view":"settings",
                "theme":"light","motion":"reduce","sync_auto":false,
                "nav_width":260.0,"selected_deck":42,
                "expanded_decks":["Topic"],"deck_query":"foo",
                "browse_query":"bar","review_all_decks":true,
                "nav_expanded_width":220.0,"browse_expanded":["Deck"],
                "browse_selected":9,"study_preset":1,
                "add_card":{"deck":3,"model_index":1,"fields":["front"]}}"#,
        )
        .expect("older ui state");
        assert_eq!(
            state,
            UiState {
                nav_width: Some(260.0),
                add_card_deck: None,
            }
        );

        let written = serde_json::to_value(&state).expect("serialize ui state");
        let keys = written.as_object().expect("ui state object");
        assert_eq!(keys.len(), 2, "{written}");
        assert!(keys.contains_key("nav_width"), "{written}");
        assert!(keys.contains_key("add_card_deck"), "{written}");
    }

    #[test]
    fn reduced_motion_setting_is_optional_and_validated() {
        assert_eq!(
            parse("[ui]\nreduce_motion = true\n").ui.reduce_motion,
            Some(true)
        );
        assert_eq!(
            parse("[ui]\nreduce_motion = false\n").ui.reduce_motion,
            Some(false)
        );
        assert_eq!(parse("").ui.reduce_motion, None);
        assert_eq!(
            parse("[ui]\nreduce_motion = 'yes'\n").ui.reduce_motion,
            None
        );
        let config = parse("[ui]\nreduce_motion = true\n");
        let settings = Settings::resolve(&config, DataPaths::default());
        assert_eq!(settings.reduce_motion, Some(true));
    }

    #[test]
    fn amoled_defaults_off_and_parses_a_bool() {
        assert!(!parse("").ui.amoled);
        assert!(parse("[ui]\namoled = true\n").ui.amoled);
        assert!(!parse("[ui]\namoled = 'yes'\n").ui.amoled);
        let config = parse("[ui]\namoled = true\n");
        let settings = Settings::resolve(&config, DataPaths::default());
        assert!(settings.amoled);
    }

    #[test]
    fn math_syntax_defaults_to_latex_and_parses_typst() {
        assert_eq!(parse("").ui.math_syntax, MathSyntax::Latex);
        assert_eq!(
            parse("[ui]\nmath_syntax = 'typst'\n").ui.math_syntax,
            MathSyntax::Typst
        );
        assert_eq!(
            parse("[ui]\nmath_syntax = 'latex'\n").ui.math_syntax,
            MathSyntax::Latex
        );
        assert_eq!(
            parse("[ui]\nmath_syntax = 'Typst'\n").ui.math_syntax,
            MathSyntax::Latex
        );
        let config = parse("[ui]\nmath_syntax = 'typst'\n");
        let settings = Settings::resolve(&config, DataPaths::default());
        assert_eq!(settings.math_syntax, MathSyntax::Typst);
    }

    #[test]
    fn every_ui_key_survives_a_serialize_parse_round_trip() {
        let ui = UiConfig {
            theme: ThemeChoice::Light,
            font_size: 21.0,
            review_batch_size: 7,
            show_keyboard_hints: false,
            reduce_motion: Some(false),
            math_syntax: MathSyntax::Typst,
            amoled: true,
        };
        let text = toml::to_string(&Config {
            ui: ui.clone(),
            ..Config::default()
        })
        .expect("serialize config");
        assert_eq!(parse(&text).ui, ui);
    }

    #[test]
    fn settings_serialize_the_math_syntax_key() {
        let text = toml::to_string(&Settings {
            math_syntax: MathSyntax::Typst,
            ..Settings::default()
        })
        .expect("serialize settings");
        assert!(text.contains("math_syntax"), "{text}");
        assert!(text.contains("typst"), "{text}");
    }
}
