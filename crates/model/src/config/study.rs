//! The `[study]` table: leech handling.

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::invalid;

/// Local study preferences stored in `[study]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StudyConfig {
    #[serde(deserialize_with = "leech_enabled_field")]
    pub leech_enabled: bool,
}

impl Default for StudyConfig {
    fn default() -> Self {
        Self {
            leech_enabled: true,
        }
    }
}

fn leech_enabled_field<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    bool::deserialize(deserializer).map_or_else(
        |_| {
            invalid("study.leech_enabled");
            Ok(true)
        },
        Ok,
    )
}

#[cfg(test)]
mod tests {
    use super::StudyConfig;
    use crate::config::Settings;
    use crate::config::parse;

    #[test]
    fn study_defaults_are_stable() {
        let study = StudyConfig::default();
        assert!(study.leech_enabled);
        assert_eq!(parse("").study, study);
        assert_eq!(Settings::default().study, study);
    }

    #[test]
    fn study_section_is_parsed() {
        let config = parse("[study]\nleech_enabled = false\n");
        assert!(!config.study.leech_enabled);
        let text = toml::to_string(&config).unwrap();
        assert_eq!(parse(&text), config);
    }

    #[test]
    fn study_invalid_values_and_unknown_keys_fall_back_by_field() {
        let config = parse("[study]\nleech_enabled = 'yes'\nleech = true\n");
        assert!(config.study.leech_enabled);
    }
}
