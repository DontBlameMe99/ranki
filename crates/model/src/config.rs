mod backup;
mod defaults;
mod scheduler;
mod settings;
mod shortcuts;
mod study;
mod sync;
mod ui;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::de::DeserializeOwned;

pub use backup::BackupConfig;
pub use backup::DEFAULT_BACKUP_KEEP;
pub use backup::MAX_BACKUP_KEEP;
pub use defaults::DefaultsConfig;
pub use defaults::MAX_LIMIT;
pub use scheduler::SchedulerConfig;
pub use settings::DataPaths;
pub use settings::Settings;
pub use settings::apply_shortcuts_settings;
pub use settings::apply_ui_settings;
pub use shortcuts::MAX_KEY_CHARS;
pub use shortcuts::Shortcuts;
pub use study::StudyConfig;
pub use sync::SyncConfig;
pub use sync::SyncSettings;
pub use sync::read_sync_key;
pub use sync::valid_sync_key;
pub use ui::MathSyntax;
pub use ui::ThemeChoice;
pub use ui::UiConfig;
pub use ui::UiState;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub ui: UiConfig,
    pub scheduler: SchedulerConfig,
    pub sync: SyncConfig,
    pub study: StudyConfig,
    pub shortcuts: Shortcuts,
    pub backup: BackupConfig,
    pub defaults: DefaultsConfig,
}

const UI_KEYS: &[&str] = &[
    "theme",
    "review_batch_size",
    "reduce_motion",
    "math_syntax",
    "amoled",
];
const SCHEDULER_KEYS: &[&str] = &[
    "desired_retention",
    "auto_optimize",
    "params",
    "decay",
    "last_optimized",
    "reviews_since",
];

const STUDY_KEYS: &[&str] = &["leech_enabled"];

const MOVED_STUDY_KEYS: &[&str] =
    &["again", "hard", "good", "easy", "suspend", "bury"];

const BACKUP_KEYS: &[&str] = &["enabled", "include_media", "keep"];

const DEFAULTS_KEYS: &[&str] = &["rollover", "new_per_day", "reviews_per_day"];

const UI_SECTION: SectionSpec<'static> = SectionSpec::new("ui", UI_KEYS);
const SCHEDULER_SECTION: SectionSpec<'static> =
    SectionSpec::new("scheduler", SCHEDULER_KEYS);
const STUDY_SECTION: SectionSpec<'static> =
    SectionSpec::new("study", STUDY_KEYS).with_moved(MOVED_STUDY_KEYS);
const BACKUP_SECTION: SectionSpec<'static> =
    SectionSpec::new("backup", BACKUP_KEYS);
const DEFAULTS_SECTION: SectionSpec<'static> =
    SectionSpec::new("defaults", DEFAULTS_KEYS);

struct SectionSpec<'a> {
    name: &'a str,
    allowed: &'a [&'a str],
    moved: &'a [&'a str],
}

impl<'a> SectionSpec<'a> {
    const fn new(name: &'a str, allowed: &'a [&'a str]) -> Self {
        Self {
            name,
            allowed,
            moved: &[],
        }
    }

    const fn with_moved(self, moved: &'a [&'a str]) -> Self {
        Self {
            name: self.name,
            allowed: self.allowed,
            moved,
        }
    }

    fn read<T: DeserializeOwned + Default>(&self, root: &toml::Table) -> T {
        let Some(value) = root.get(self.name) else {
            return T::default();
        };
        self.read_value(value)
    }

    fn read_value<T: DeserializeOwned + Default>(
        &self,
        value: &toml::Value,
    ) -> T {
        let Some(table) = value.as_table() else {
            warn(&format!("[{}] must be a table; using defaults", self.name));
            return T::default();
        };
        self.read_table(table.clone())
    }

    fn read_table<T: DeserializeOwned + Default>(
        &self,
        mut table: toml::Table,
    ) -> T {
        table.retain(|key, _| self.keep_key(key));
        match toml::Value::Table(table).try_into::<T>() {
            Ok(section) => section,
            Err(error) => {
                warn(&format!(
                    "[{}] could not be read: {error}; using defaults",
                    self.name
                ));
                T::default()
            }
        }
    }

    fn keep_key(&self, key: &str) -> bool {
        if self.allowed.contains(&key) {
            return true;
        }
        if self.moved.contains(&key) {
            return false;
        }
        warn(&format!("{}.{key} is unknown; ignoring", self.name));
        false
    }
}

struct FieldSpec<T> {
    key: &'static str,
    fallback: T,
}

impl<T: DeserializeOwned> FieldSpec<T> {
    const fn new(key: &'static str, fallback: T) -> Self {
        Self { key, fallback }
    }

    fn parse<'de, D>(
        self,
        deserializer: D,
        accepts: impl FnOnce(&T) -> bool,
    ) -> T
    where
        D: Deserializer<'de>,
    {
        match T::deserialize(deserializer) {
            Ok(value) if accepts(&value) => value,
            _ => {
                invalid(self.key);
                self.fallback
            }
        }
    }
}

#[must_use]
pub fn parse(input: &str) -> Config {
    let Ok(value) = toml::from_str::<toml::Value>(input) else {
        warn("config is not valid TOML; using defaults");
        return Config::default();
    };
    let Some(root) = value.as_table() else {
        warn("config root must be a table; using defaults");
        return Config::default();
    };
    if root.contains_key("general") {
        warn("general is ignored; Ranki manages its own data directory");
    }
    let mut shortcuts = saved_shortcuts(root);
    migrate_moved_answer_keys(root, &mut shortcuts);
    Config {
        ui: UI_SECTION.read(root),
        scheduler: SCHEDULER_SECTION.read(root),
        sync: sync::section(root),
        study: STUDY_SECTION.read(root),
        shortcuts,
        backup: BACKUP_SECTION.read(root),
        defaults: DEFAULTS_SECTION.read(root),
    }
}

fn saved_shortcuts(root: &toml::Table) -> Shortcuts {
    let Some(value) = root.get("shortcuts") else {
        return Shortcuts::default();
    };
    let Some(table) = value.as_table() else {
        warn("[shortcuts] must be a table; using defaults");
        return Shortcuts::default();
    };
    let mut shortcuts = Shortcuts::default();
    for (id, value) in table {
        let Some(key) = value.as_str() else {
            warn(&format!("shortcuts.{id} must be a string; ignoring"));
            continue;
        };
        if !shortcuts.insert(id, key) {
            warn(&format!(
                "shortcuts.{id} is over {MAX_KEY_CHARS} characters; ignoring"
            ));
        }
    }
    shortcuts
}

fn migrate_moved_answer_keys(root: &toml::Table, shortcuts: &mut Shortcuts) {
    let Some(study) = root.get("study").and_then(toml::Value::as_table) else {
        return;
    };
    for id in MOVED_STUDY_KEYS {
        if shortcuts.get(id).is_some() {
            continue;
        }
        let Some(key) = study.get(*id).and_then(toml::Value::as_str) else {
            continue;
        };
        if key.trim() == moved_answer_default(id) {
            continue;
        }
        if shortcuts.insert(*id, key) {
            warn(&format!("study.{id} moved to [shortcuts] {id}; using it"));
        }
    }
}

fn moved_answer_default(id: &str) -> &'static str {
    match id {
        "again" => "1",
        "hard" => "2",
        "good" => "3",
        "easy" => "4",
        "suspend" => "@",
        _ => "-",
    }
}

fn optional_text<'de, D>(deserializer: D, key: &'static str) -> Option<String>
where
    D: Deserializer<'de>,
{
    let field: FieldSpec<Option<String>> = FieldSpec::new(key, None);
    field.parse(deserializer, |value| {
        value.as_ref().is_some_and(|text| !text.trim().is_empty())
    })
}

fn warn(message: &str) {
    eprintln!("ranki: config: {message}");
}

fn invalid(key: &str) {
    warn(&format!("{key} has an invalid value; using its default"));
}

macro_rules! checked_field {
    ($name:ident, $ty:ty, $key:literal, optional) => {
        fn $name<'de, D>(deserializer: D) -> Result<$ty, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok($crate::config::optional_text(deserializer, $key))
        }
    };
    ($name:ident, $ty:ty, $key:literal, $fallback:expr, $($text:literal => $variant:expr),+ $(,)?) => {
        fn $name<'de, D>(deserializer: D) -> Result<$ty, D::Error>
        where
            D: Deserializer<'de>,
        {
            let value = $crate::config::FieldSpec::<String>::new($key, String::new())
                .parse(deserializer, |text: &String| !text.trim().is_empty());
            Ok(match value.as_str() {
                $($text => $variant,)+
                _ => {
                    if !value.is_empty() {
                        $crate::config::invalid($key);
                    }
                    $fallback
                }
            })
        }
    };
    ($name:ident, $ty:ty, $key:literal, $default:expr, $accepts:expr) => {
        fn $name<'de, D>(deserializer: D) -> Result<$ty, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(
                $crate::config::FieldSpec::<$ty>::new($key, $default)
                    .parse(deserializer, $accepts),
            )
        }
    };
    ($name:ident, $ty:ty, $key:literal, $default:expr, $accepts:expr, $map:expr) => {
        fn $name<'de, D>(deserializer: D) -> Result<$ty, D::Error>
        where
            D: Deserializer<'de>,
        {
            let parsed: $ty =
                $crate::config::FieldSpec::<$ty>::new($key, $default)
                    .parse(deserializer, $accepts);
            Ok($map(parsed))
        }
    };
}

pub(crate) use checked_field;
