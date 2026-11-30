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

use super::Config;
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

/// The user's animation preference, stored as an overlay in `ui-state.toml`.
///
/// `System` is explicit here: `None` in `Settings::reduce_motion` means the
/// desktop preference, and an absent overlay key means the config file wins.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum MotionChoice {
    Reduce,
    Full,
    #[default]
    System,
}

impl MotionChoice {
    /// Converts the resolved setting into the saved choice.
    #[must_use]
    pub const fn from_setting(setting: Option<bool>) -> Self {
        match setting {
            Some(true) => Self::Reduce,
            Some(false) => Self::Full,
            None => Self::System,
        }
    }

    /// Converts the saved choice back into the resolved setting.
    #[must_use]
    pub const fn setting(self) -> Option<bool> {
        match self {
            Self::Reduce => Some(true),
            Self::Full => Some(false),
            Self::System => None,
        }
    }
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
}

/// Window layout stored by the GUI in its own state file.
///
/// This is deliberately separate from `config.toml`, which may be managed by
/// Home Manager. Every field is optional in serialized form so older files and
/// hand-written files keep working.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    pub view: UiView,
    pub previous_view: UiView,
    /// `None` lets the configured theme win.
    pub theme: Option<ThemeChoice>,
    /// Clamped to the rail's range when the window opens.
    pub nav_width: Option<f32>,
    /// Deck id, rather than a row index, so reordering cannot change the pick.
    pub selected_deck: Option<Id>,
    pub expanded_decks: Vec<String>,
    pub deck_query: String,
    pub browse_query: String,
    pub review_all_decks: bool,
    /// `None` lets the configured motion preference win.
    pub motion: Option<MotionChoice>,
    /// `None` lets the configured auto-sync flag win.
    pub sync_auto: Option<bool>,
    pub study_preset: Option<Id>,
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

impl UiState {
    /// Applies saved window choices before CLI flags and config values resolve.
    /// Fields absent from an older state file leave the config untouched.
    pub const fn apply_to_config(&self, config: &mut Config) {
        if let Some(theme) = self.theme {
            config.ui.theme = theme;
        }
        if let Some(motion) = self.motion {
            config.ui.reduce_motion = motion.setting();
        }
        if let Some(auto) = self.sync_auto {
            config.sync.auto_sync = auto;
        }
    }
}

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
        let state: UiState = toml::from_str(
            "view = 'browse'\nprevious_view = 'settings'\n\
             theme = 'light'\nnav_width = 140.0\nselected_deck = 42\n\
             expanded_decks = ['Topic', 'Other']\ndeck_query = 'foo'\n\
             browse_query = 'bar'\nreview_all_decks = true\n\
             motion = 'reduce'\nsync_auto = false\nstudy_preset = 7\n\
             nav_expanded_width = 220.0\n\
             browse_expanded = ['Deck']\nbrowse_selected = 9\n\
             [add_card]\ndeck = 3\nmodel_index = 1\nfields = ['front']\n\
             tags = 'tag'\ndeck_filter = 'deck'\n\
             tag_chips = ['chip']\ncolor_hex = '#fff'\n",
        )
        .expect("ui state");
        assert_eq!(state.view, UiView::Browse);
        assert_eq!(state.previous_view, UiView::Settings);
        assert_eq!(state.theme, Some(ThemeChoice::Light));
        assert_eq!(state.nav_width, Some(140.0));
        assert_eq!(state.selected_deck, Some(42));
        assert_eq!(state.expanded_decks, ["Topic", "Other"]);
        assert_eq!(state.deck_query, "foo");
        assert_eq!(state.browse_query, "bar");
        assert!(state.review_all_decks);
        assert_eq!(state.motion, Some(super::MotionChoice::Reduce));
        assert_eq!(state.sync_auto, Some(false));
        assert_eq!(state.study_preset, Some(7));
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
        let text = toml::to_string(&state).expect("serialize ui state");
        assert_eq!(
            toml::from_str::<UiState>(&text).expect("parse ui state"),
            state
        );
    }

    #[test]
    fn ui_state_defaults_when_older_or_invalid() {
        let state: UiState =
            toml::from_str("view = 'nope'\nnav_width = 'wide'\n")
                .unwrap_or_default();
        assert_eq!(state, UiState::default());
    }

    #[test]
    fn saved_ui_choices_overlay_the_declarative_config() {
        let saved = UiState {
            theme: Some(ThemeChoice::Light),
            motion: Some(super::MotionChoice::Reduce),
            sync_auto: Some(false),
            ..UiState::default()
        };
        let mut config = parse(
            "[ui]\ntheme = 'dark'\nreduce_motion = false\n\
             [sync]\nauto_sync = true\n",
        );
        saved.apply_to_config(&mut config);
        assert_eq!(config.ui.theme, ThemeChoice::Light);
        assert_eq!(config.ui.reduce_motion, Some(true));
        assert!(!config.sync.auto_sync);

        let before = config.clone();
        UiState::default().apply_to_config(&mut config);
        assert_eq!(config, before);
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
