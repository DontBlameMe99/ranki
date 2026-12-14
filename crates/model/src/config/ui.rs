use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked_field;
use super::{checked, invalid};
use crate::Id;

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

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum MathSyntax {
    #[default]
    Latex,
    Typst,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    #[serde(deserialize_with = "nav_width_field")]
    pub nav_width: Option<f32>,
    pub add_card_deck: Option<Id>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiConfig {
    #[serde(deserialize_with = "theme_field")]
    pub theme: ThemeChoice,
    #[serde(deserialize_with = "batch_size_field")]
    pub review_batch_size: usize,
    #[serde(default, deserialize_with = "reduced_motion_field")]
    pub reduce_motion: Option<bool>,
    #[serde(deserialize_with = "math_syntax_field")]
    pub math_syntax: MathSyntax,
    #[serde(default, deserialize_with = "amoled_field")]
    pub amoled: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            review_batch_size: 20,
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
    checked(deserializer, key, String::new(), |value| {
        !value.trim().is_empty()
    })
}

checked_field!(
    theme_field,
    ThemeChoice,
    "ui.theme",
    ThemeChoice::System,
    "dark" => ThemeChoice::Dark,
    "light" => ThemeChoice::Light,
    "system" => ThemeChoice::System
);
checked_field!(
    math_syntax_field,
    MathSyntax,
    "ui.math_syntax",
    MathSyntax::Latex,
    "latex" => MathSyntax::Latex,
    "typst" => MathSyntax::Typst
);
checked_field!(
    batch_size_field,
    usize,
    "ui.review_batch_size",
    20,
    |value| (1..=500).contains(value)
);
checked_field!(amoled_field, bool, "ui.amoled", false, |_| true);
checked_field!(
    reduced_motion_field,
    Option<bool>,
    "ui.reduce_motion",
    None,
    |_| true
);

fn nav_width_field<'de, D>(deserializer: D) -> Result<Option<f32>, D::Error>
where
    D: Deserializer<'de>,
{
    let parsed: Result<Option<f32>, D::Error> =
        checked(deserializer, "nav_width", None, |_| true);
    parsed.map(|width| width.map(f32::round))
}

#[cfg(test)]
mod tests {
    use super::UiState;

    #[test]
    fn a_state_file_that_named_settings_keeps_only_the_window_state() {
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
}
