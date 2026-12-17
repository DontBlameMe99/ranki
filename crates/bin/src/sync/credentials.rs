use std::env;
use std::fs;
use std::path::Path;

use crate::config::CliSyncOverrides;
use crate::config::cli_sync_overrides;
use ranki_model::Settings;
use ranki_model::read_sync_key;
use ranki_model::valid_sync_key;
use ranki_sync::Credentials;
use ranki_sync::SyncClient;
use ranki_sync::SyncError;
use ranki_sync::SyncPaths;
use ranki_sync::SyncState;
use ranki_sync::SyncTransport;
#[cfg(feature = "desktop")]
use ranki_sync::set_host_key;

pub struct SyncAuth {
    pub host_key: Option<String>,
    pub login: Option<Credentials>,
}

pub struct SyncEnv {
    pub username: Option<String>,
    pub password: Option<String>,
    pub hkey: Option<String>,
}

impl SyncEnv {
    pub fn auth(
        &self,
        settings: &Settings,
        cli: &CliSyncOverrides,
    ) -> Option<SyncAuth> {
        let file_key =
            settings.sync.hkey_file.as_deref().and_then(read_sync_key);
        let cli_file_key = cli.hkey_file.as_deref().and_then(read_sync_key);
        let host_key = cli_file_key.or_else(|| self.hkey.clone()).or(file_key);
        let username = cli
            .username
            .clone()
            .or_else(|| self.username.clone())
            .or_else(|| settings.sync.username.clone())
            .and_then(non_empty);
        let login = match (username, self.password.clone().and_then(non_empty))
        {
            (Some(name), Some(password)) => {
                Some(Credentials::new(name, password))
            }
            _ => None,
        };
        if host_key.is_none() && login.is_none() {
            return None;
        }
        Some(SyncAuth { host_key, login })
    }
}

#[must_use]
pub fn read_env() -> SyncEnv {
    SyncEnv {
        username: env::var("RANKI_SYNC_USERNAME").ok().and_then(non_empty),
        password: env::var("RANKI_SYNC_PASSWORD").ok().and_then(non_empty),
        hkey: env::var("RANKI_SYNC_HKEY")
            .ok()
            .and_then(|key| valid_sync_key(&key).then_some(key)),
    }
}

fn read_state(path: &Path) -> Option<SyncState> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<SyncState>(&text).ok())
}

#[must_use]
pub fn has_stored_key(settings: &Settings) -> bool {
    read_state(&settings.paths.sync_state)
        .is_some_and(|state| !state.host_key.is_empty())
}

#[cfg(feature = "desktop")]
#[must_use]
pub fn hand_key_to_window(
    settings: &Settings,
    auth: Option<&SyncAuth>,
) -> bool {
    if let Some(key) =
        auth.and_then(|credentials| credentials.host_key.as_deref())
        && let Err(error) = set_host_key(&settings.paths.sync_state, key)
    {
        eprintln!("ranki: sync: cannot store the host key: {error}");
    }
    has_stored_key(settings)
}

#[cfg(test)]
#[must_use]
pub fn load_auth(settings: &Settings, env: &SyncEnv) -> Option<SyncAuth> {
    let overrides = cli_sync_overrides();
    env.auth(settings, &overrides)
}

fn effective_key_file<'a>(
    settings: &'a Settings,
    cli: &'a CliSyncOverrides,
) -> Option<&'a Path> {
    cli.hkey_file
        .as_deref()
        .or(settings.sync.hkey_file.as_deref())
}

pub fn configured_key_unusable(settings: &Settings) -> bool {
    let cli = cli_sync_overrides();
    let Some(path) = effective_key_file(settings, &cli) else {
        return false;
    };
    read_sync_key(path).is_none()
}

pub fn startup_credentials(
    settings: &Settings,
    manual: bool,
) -> (Option<SyncAuth>, bool) {
    let cli = cli_sync_overrides();
    let key_file = effective_key_file(settings, &cli);
    let enabled = settings.sync.enabled && settings.sync.auto;
    let sync_env = (enabled || manual).then(read_env);
    let cli_file_key = cli.hkey_file.as_deref().and_then(read_sync_key);
    let env_key = sync_env
        .as_ref()
        .and_then(|values| values.hkey.as_deref())
        .is_some_and(valid_sync_key);
    let key_file_invalid = cli_file_key.is_none()
        && !env_key
        && key_file.is_some_and(|path| read_sync_key(path).is_none());
    let auto_enabled = enabled && !key_file_invalid;
    if let Some(path) = key_file
        && key_file_invalid
        && enabled
        && !manual
    {
        eprintln!(
            "ranki: sync: ignoring unusable key file {}; auto sync is off",
            path.display()
        );
    }
    if !manual && !auto_enabled {
        return (None, false);
    }
    let auth = sync_env
        .as_ref()
        .and_then(|values| values.auth(settings, &cli));
    let automatic = auto_enabled
        && !manual
        && (auth.is_some() || (!key_file_invalid && has_stored_key(settings)));
    (auth, automatic)
}

pub fn build_client<T: SyncTransport>(
    transport: T,
    settings: &Settings,
    auth: Option<&SyncAuth>,
) -> Result<SyncClient<T>, SyncError> {
    if let Some(key) =
        auth.and_then(|credentials| credentials.host_key.as_deref())
    {
        ranki_sync::set_host_key(&settings.paths.sync_state, key)
            .map_err(|error| SyncError::State(error.to_string()))?;
    }
    let paths = SyncPaths::new(
        &settings.paths.collection,
        &settings.paths.media_dir,
        &settings.paths.sync_state,
    );
    SyncClient::new(transport, paths)
}

fn non_empty(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {

    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use ranki_sync::Credentials;

    use super::SyncEnv;

    use super::load_auth;
    use crate::config::CliSyncOverrides;

    use crate::sync::fixtures::settings;

    #[cfg(unix)]
    #[test]
    fn cli_overrides_beat_environment() {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = settings(directory.path());
        settings.sync.username = Some(String::from("config-user"));
        let key_path = directory.path().join("cli-hkey");
        fs::write(&key_path, "cli-hkey\n").unwrap();
        fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600))
            .unwrap();
        let cli = CliSyncOverrides {
            username: Some(String::from("cli-user")),
            hkey_file: Some(key_path),
            endpoint: None,
        };
        let password = settings.paths.collection.display().to_string();
        let env = SyncEnv {
            username: Some(String::from("env-user")),
            password: Some(password.clone()),
            hkey: Some(String::from("env-hkey")),
        };
        let auth = env.auth(&settings, &cli).unwrap();
        assert_eq!(auth.host_key.as_deref(), Some("cli-hkey"));
        assert_eq!(auth.login, Some(Credentials::new("cli-user", password)));
    }

    #[cfg(unix)]
    #[test]
    fn host_key_file_must_be_private() {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = settings(directory.path());
        let path = directory.path().join("hkey");
        fs::write(&path, "file-hkey\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        settings.sync.hkey_file = Some(path.clone());
        let auth = load_auth(
            &settings,
            &SyncEnv {
                username: None,
                password: None,
                hkey: None,
            },
        )
        .unwrap();
        assert_eq!(auth.host_key.as_deref(), Some("file-hkey"));

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            load_auth(
                &settings,
                &SyncEnv {
                    username: None,
                    password: None,
                    hkey: None,
                },
            )
            .is_none()
        );
    }
}
