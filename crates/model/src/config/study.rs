//! The `[study]` table: leech handling and the review shortcut keys.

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
    #[serde(deserialize_with = "again_field")]
    pub again: String,
    #[serde(deserialize_with = "hard_field")]
    pub hard: String,
    #[serde(deserialize_with = "good_field")]
    pub good: String,
    #[serde(deserialize_with = "easy_field")]
    pub easy: String,
    #[serde(deserialize_with = "suspend_field")]
    pub suspend: String,
    #[serde(deserialize_with = "bury_field")]
    pub bury: String,
}

impl Default for StudyConfig {
    fn default() -> Self {
        Self {
            leech_enabled: true,
            again: String::from("1"),
            hard: String::from("2"),
            good: String::from("3"),
            easy: String::from("4"),
            suspend: String::from("@"),
            bury: String::from("-"),
        }
    }
}

impl StudyConfig {
    /// Key shown for one answer rating.
    #[must_use]
    pub fn answer_key(&self, rating: crate::Rating) -> &str {
        match rating {
            crate::Rating::Again => &self.again,
            crate::Rating::Hard => &self.hard,
            crate::Rating::Good => &self.good,
            crate::Rating::Easy => &self.easy,
        }
    }

    /// Sets the key shown for one answer rating.
    pub fn set_answer_key(
        &mut self,
        rating: crate::Rating,
        key: impl Into<String>,
    ) {
        match rating {
            crate::Rating::Again => self.again = key.into(),
            crate::Rating::Hard => self.hard = key.into(),
            crate::Rating::Good => self.good = key.into(),
            crate::Rating::Easy => self.easy = key.into(),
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

fn answer_key_field<'de, D>(
    deserializer: D,
    field: &str,
    default: &str,
) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    String::deserialize(deserializer).map_or_else(
        |_| {
            invalid(field);
            Ok(default.to_owned())
        },
        |value| {
            let key = value.trim();
            if key.chars().count() <= 24 {
                Ok(key.to_owned())
            } else {
                invalid(field);
                Ok(default.to_owned())
            }
        },
    )
}

fn again_field<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    answer_key_field(deserializer, "study.again", "1")
}

fn hard_field<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    answer_key_field(deserializer, "study.hard", "2")
}

fn good_field<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    answer_key_field(deserializer, "study.good", "3")
}

fn easy_field<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    answer_key_field(deserializer, "study.easy", "4")
}

fn suspend_field<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    answer_key_field(deserializer, "study.suspend", "@")
}

fn bury_field<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    answer_key_field(deserializer, "study.bury", "-")
}

#[cfg(test)]
mod tests {
    use super::StudyConfig;
    use crate::Rating;
    use crate::config::Settings;
    use crate::config::parse;

    #[test]
    fn study_defaults_are_stable() {
        let study = StudyConfig::default();
        assert!(study.leech_enabled);
        assert_eq!(study.again, "1");
        assert_eq!(study.hard, "2");
        assert_eq!(study.good, "3");
        assert_eq!(study.easy, "4");
        assert_eq!(study.suspend, "@");
        assert_eq!(study.bury, "-");
        assert_eq!(parse("").study, study);
        assert_eq!(Settings::default().study, study);
    }

    #[test]
    fn study_section_is_parsed() {
        let config = parse(
            "[study]\nleech_enabled = false\nagain = ' a '\nhard = '2'\n\
             good = '3'\neasy = '4'\nsuspend = ' ! '\nbury = '-'\n",
        );
        assert!(!config.study.leech_enabled);
        assert_eq!(config.study.again, "a");
        assert_eq!(config.study.hard, "2");
        assert_eq!(config.study.good, "3");
        assert_eq!(config.study.easy, "4");
        assert_eq!(config.study.suspend, "!");
        assert_eq!(config.study.bury, "-");
        let text = toml::to_string(&config).unwrap();
        assert_eq!(parse(&text), config);
    }

    #[test]
    fn study_invalid_values_and_unknown_keys_fall_back_by_field() {
        let config = parse(
            "[study]\nleech_enabled = 'yes'\nagain = 1\nhard = '   '\n\
             good = 'abcdefghijklmnopqrstuvwxy'\neasy = '  4  '\n\
             suspend = 7\nbury = 'abcdefghijklmnopqrstuvwxy'\nleech = true\n",
        );
        assert!(config.study.leech_enabled);
        assert_eq!(config.study.again, "1");
        assert_eq!(config.study.hard, "");
        assert_eq!(config.study.good, "3");
        assert_eq!(config.study.easy, "4");
        assert_eq!(config.study.suspend, "@");
        assert_eq!(config.study.bury, "-");
    }

    #[test]
    fn answer_keys_are_mapped_and_set_for_every_rating() {
        let mut study = StudyConfig::default();
        assert_eq!(study.answer_key(Rating::Again), "1");
        assert_eq!(study.answer_key(Rating::Hard), "2");
        assert_eq!(study.answer_key(Rating::Good), "3");
        assert_eq!(study.answer_key(Rating::Easy), "4");
        for (rating, key) in [
            (Rating::Again, "a"),
            (Rating::Hard, "b"),
            (Rating::Good, "c"),
            (Rating::Easy, "d"),
        ] {
            study.set_answer_key(rating, key);
            assert_eq!(study.answer_key(rating), key);
        }
    }
}
