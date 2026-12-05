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

/// Screen the window restores on the next launch.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum UiView {
    #[default]
    Decks,
    Browse,
    Review,
    AddCard,
    Settings,
    Statistics,
    NoteTypes,
    Tags,
}

/// Durable window state stored by the GUI in `ui-state.json` under the cache
/// directory: the last screen, the layout, the filters, and the Add Card draft.
///
/// Settings never live here. The theme, the motion preference and auto sync are
/// configuration, they belong in `config.toml`, and keeping a copy here would
/// mean two files disagreeing about the same value. Every field is optional in
/// serialized form so older files and hand-written files keep working. Unknown
/// keys, such as the theme an older build wrote, are ignored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    pub view: UiView,
    pub previous_view: UiView,
    /// Clamped to the rail's range when the window opens.
    pub nav_width: Option<f32>,
    /// Deck id, rather than a row index, so reordering cannot change the pick.
    pub selected_deck: Option<Id>,
    pub expanded_decks: Vec<String>,
    pub deck_query: String,
    pub browse_query: String,
    pub review_all_decks: bool,
    pub nav_expanded_width: Option<f32>,
    pub browse_expanded: Vec<String>,
    pub browse_selected: Option<Id>,
    pub add_card: AddCardUi,
}

/// An in-progress Add Card form. Field text and tags survive a restart; the
/// picker geometry, previews, and editor session do not.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AddCardUi {
    pub deck: Option<Id>,
    pub model_index: usize,
    pub fields: Vec<String>,
    pub tags: String,
    pub deck_filter: String,
    pub tag_chips: Vec<String>,
    pub color_hex: String,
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

#[cfg(test)]
mod tests {
    use super::UiView;
    use super::{MathSyntax, ThemeChoice, UiConfig, UiState};
    use crate::config::Config;
    use crate::config::DataPaths;
    use crate::config::Settings;
    use crate::config::parse;

    #[test]
    fn ui_state_round_trips() {
        let state: UiState = serde_json::from_str(
            r##"{"view":"browse","previous_view":"settings",
                "nav_width":140.0,"selected_deck":42,
                "expanded_decks":["Topic","Other"],"deck_query":"foo",
                "browse_query":"bar","review_all_decks":true,
                "nav_expanded_width":220.0,"browse_expanded":["Deck"],
                "browse_selected":9,
                "add_card":{"deck":3,"model_index":1,"fields":["front"],
                "tags":"tag","deck_filter":"deck","tag_chips":["chip"],
                "color_hex":"#fff"}}"##,
        )
        .expect("ui state");
        assert_eq!(state.view, UiView::Browse);
        assert_eq!(state.previous_view, UiView::Settings);
        assert_eq!(state.nav_width, Some(140.0));
        assert_eq!(state.selected_deck, Some(42));
        assert_eq!(state.expanded_decks, ["Topic", "Other"]);
        assert_eq!(state.deck_query, "foo");
        assert_eq!(state.browse_query, "bar");
        assert!(state.review_all_decks);
        assert_eq!(state.nav_expanded_width, Some(220.0));
        assert_eq!(state.browse_expanded, ["Deck"]);
        assert_eq!(state.browse_selected, Some(9));
        assert_eq!(state.add_card.deck, Some(3));
        assert_eq!(state.add_card.model_index, 1);
        assert_eq!(state.add_card.fields, ["front"]);
        assert_eq!(state.add_card.tags, "tag");
        assert_eq!(state.add_card.deck_filter, "deck");
        assert_eq!(state.add_card.tag_chips, ["chip"]);
        assert_eq!(state.add_card.color_hex, "#fff");
        let text = serde_json::to_string(&state).expect("serialize ui state");
        assert_eq!(
            serde_json::from_str::<UiState>(&text).expect("parse ui state"),
            state
        );
    }

    #[test]
    fn ui_state_defaults_when_older_or_invalid() {
        assert_eq!(
            serde_json::from_str::<UiState>(r#"{"view":"browse"}"#)
                .expect("older ui state"),
            UiState {
                view: UiView::Browse,
                ..UiState::default()
            }
        );
        let state: UiState =
            serde_json::from_str(r#"{"view":"nope","nav_width":"wide"}"#)
                .unwrap_or_default();
        assert_eq!(state, UiState::default());
    }

    #[test]
    fn saved_state_ignores_keys_that_are_settings() {
        // Older builds wrote the theme, motion and auto sync into the state
        // file. Those are configuration, so an old file still loads, and the
        // settings it names are dropped rather than reapplied on top of
        // `config.toml`.
        let state: UiState = serde_json::from_str(
            r#"{"view":"browse","theme":"light","motion":"reduce",
                "sync_auto":false,"nav_width":260.0}"#,
        )
        .expect("older ui state");
        assert_eq!(
            state,
            UiState {
                view: UiView::Browse,
                nav_width: Some(260.0),
                ..UiState::default()
            }
        );

        let written = serde_json::to_value(&state).expect("serialize ui state");
        let keys = written.as_object().expect("ui state object");
        for setting in ["theme", "motion", "sync_auto"] {
            assert!(
                !keys.contains_key(setting),
                "{setting} is a setting and must not be written to the state file"
            );
        }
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
