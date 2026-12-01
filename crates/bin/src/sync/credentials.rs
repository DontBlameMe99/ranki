//! Sync credentials, host-key policy, and the client they build.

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
use ranki_sync::SyncState;
use ranki_sync::SyncTransport;
#[cfg(feature = "desktop")]
use ranki_sync::set_host_key;

/// Credentials loaded for one process. Passwords are only held for login.
pub(crate) struct SyncAuth {
    pub(super) host_key: Option<String>,
    pub(super) login: Option<Credentials>,
}

/// Environment values used by [`load_auth`], kept separate for testing.
pub(super) struct SyncEnv {
    pub username: Option<String>,
    pub password: Option<String>,
    pub hkey: Option<String>,
}

#[cfg(test)]
impl SyncAuth {
    /// Credentials that only carry a host key, as a finished login leaves them.
    pub(super) fn stored(host_key: &str) -> Self {
        Self {
            host_key: Some(String::from(host_key)),
            login: None,
        }
    }
}

/// Reads the credential environment variables without ever echoing them.
#[must_use]
pub(super) fn read_env() -> SyncEnv {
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

/// The host key these credentials carry, if they carry one.
#[must_use]
pub(crate) fn host_key(auth: Option<&SyncAuth>) -> Option<&str> {
    auth.and_then(|credentials| credentials.host_key.as_deref())
}

/// Whether a previous login left a host key in the local sync state.
#[must_use]
pub(crate) fn has_stored_key(settings: &Settings) -> bool {
    read_state(&settings.paths.sync_state)
        .is_some_and(|state| !state.host_key.is_empty())
}

/// Hands the host key this command resolved to the state file, so the window's
/// own startup sync can use it, and reports whether the window can sign in.
///
/// A one-time username and password is the one credential the window cannot
/// take over, so that command still syncs before it opens.
#[cfg(feature = "desktop")]
#[must_use]
pub(crate) fn hand_key_to_window(
    settings: &Settings,
    auth: Option<&SyncAuth>,
) -> bool {
    if let Some(key) = host_key(auth)
        && let Err(error) = set_host_key(&settings.paths.sync_state, key)
    {
        eprintln!("ranki: sync: cannot store the host key: {error}");
    }
    has_stored_key(settings)
}

#[cfg(test)]
/// Chooses a stored host key or a one-time username and password login.
#[must_use]
pub(super) fn load_auth(
    settings: &Settings,
    env: &SyncEnv,
) -> Option<SyncAuth> {
    let overrides = cli_sync_overrides();
    let file_key = settings.sync.hkey_file.as_deref().and_then(read_sync_key);
    load_auth_with(settings, env, &overrides, file_key)
}

fn effective_key_file<'a>(
    settings: &'a Settings,
    cli: &'a CliSyncOverrides,
) -> Option<&'a Path> {
    cli.hkey_file
        .as_deref()
        .or(settings.sync.hkey_file.as_deref())
}

pub(super) fn configured_key_unusable(settings: &Settings) -> bool {
    let cli = cli_sync_overrides();
    let Some(path) = effective_key_file(settings, &cli) else {
        return false;
    };
    read_sync_key(path).is_none()
}

#[expect(
    clippy::too_many_arguments,
    reason = "settings, environment, CLI overrides and file key stay explicit"
)]
fn load_auth_with(
    settings: &Settings,
    env: &SyncEnv,
    cli: &CliSyncOverrides,
    file_key: Option<String>,
) -> Option<SyncAuth> {
    let cli_file_key = cli.hkey_file.as_deref().and_then(read_sync_key);
    let host_key = cli_file_key.or_else(|| env.hkey.clone()).or(file_key);
    let username = cli
        .username
        .clone()
        .or_else(|| env.username.clone())
        .or_else(|| settings.sync.username.clone())
        .and_then(non_empty);
    let login = match (username, env.password.clone().and_then(non_empty)) {
        (Some(name), Some(password)) => Some(Credentials::new(name, password)),
        _ => None,
    };
    if host_key.is_none() && login.is_none() {
        return None;
    }
    Some(SyncAuth { host_key, login })
}

/// Loads sync credentials only when a command can actually sync.
///
/// Disabled sync and ordinary commands never read the environment or the
/// state file. Auto sync is enabled only with credentials, stored or supplied.
/// An unusable key file turns auto sync off unless a CLI or environment host
/// key supplies credentials.
pub(crate) fn startup_credentials(
    settings: &Settings,
    manual: bool,
) -> (Option<SyncAuth>, bool) {
    credentials_for(settings, manual, read_env, || has_stored_key(settings))
}

#[expect(
    clippy::too_many_arguments,
    reason = "settings, mode and both input seams stay explicit for tests"
)]
fn credentials_for<F, G>(
    settings: &Settings,
    manual: bool,
    env: F,
    stored_key: G,
) -> (Option<SyncAuth>, bool)
where
    F: FnOnce() -> SyncEnv,
    G: FnOnce() -> bool,
{
    let cli = cli_sync_overrides();
    let file_key = settings.sync.hkey_file.as_deref().and_then(read_sync_key);
    let key_file = effective_key_file(settings, &cli);
    let enabled = settings.sync.enabled && settings.sync.auto;
    let sync_env = (enabled || manual).then(env);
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
        .and_then(|values| load_auth_with(settings, values, &cli, file_key));
    let automatic = auto_enabled
        && !manual
        && (auth.is_some() || (!key_file_invalid && stored_key()));
    (auth, automatic)
}

pub(super) fn build_client<T: SyncTransport>(
    transport: T,
    settings: &Settings,
    auth: Option<&SyncAuth>,
) -> Result<SyncClient<T>, SyncError> {
    let state_path = settings.paths.sync_state.clone();
    if let Some(key) =
        auth.and_then(|credentials| credentials.host_key.as_deref())
    {
        ranki_sync::set_host_key(&state_path, key)
            .map_err(|error| SyncError::State(error.to_string()))?;
    }
    SyncClient::new(
        transport,
        &settings.paths.collection,
        &settings.paths.media_dir,
        &state_path,
    )
}

fn non_empty(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::path::PathBuf;

    use ranki_sync::Credentials;
    use ranki_sync::MockTransport;
    use ranki_sync::SyncOutcome;

    use super::SyncAuth;
    use super::SyncEnv;
    use super::credentials_for;
    use super::hand_key_to_window;
    use super::load_auth;
    use crate::config::CliSyncOverrides;
    use crate::sync::TransportRef;
    use crate::sync::fixtures::seed_state;
    use crate::sync::fixtures::settings;
    use crate::sync::sync_once;

    #[test]
    fn a_configured_host_key_is_handed_to_the_window() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        let auth = SyncAuth::stored("file-key");

        assert!(hand_key_to_window(&settings, Some(&auth)));
        let state = ranki_sync::SyncState::load(&settings.paths.sync_state)
            .expect("sync state");
        assert_eq!(state.host_key, "file-key");
    }

    #[test]
    fn a_login_without_a_key_still_syncs_before_the_window() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        let auth = SyncAuth {
            host_key: None,
            login: Some(Credentials::new("alice", "secret")),
        };

        assert!(!hand_key_to_window(&settings, Some(&auth)));
    }

    #[test]
    fn env_credentials_are_loaded() {
        let settings = settings(Path::new("/tmp/ranki-env"));
        let env = SyncEnv {
            username: Some(String::from("alice")),
            password: Some(String::from("secret")),
            hkey: Some(String::from("env-hkey")),
        };
        let auth = load_auth(&settings, &env).unwrap();
        assert_eq!(auth.host_key.as_deref(), Some("env-hkey"));
        assert!(auth.login.is_some());
    }

    #[test]
    fn username_falls_back_to_config() {
        let mut settings = settings(Path::new("/tmp/ranki-env"));
        settings.sync.username = Some(String::from("config-user"));
        let env = SyncEnv {
            username: None,
            password: Some(String::from("secret")),
            hkey: None,
        };
        assert!(load_auth(&settings, &env).unwrap().login.is_some());
    }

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
        };
        let password = settings.paths.collection.display().to_string();
        let env = SyncEnv {
            username: Some(String::from("env-user")),
            password: Some(password.clone()),
            hkey: Some(String::from("env-hkey")),
        };
        let auth = super::load_auth_with(&settings, &env, &cli, None).unwrap();
        assert_eq!(auth.host_key.as_deref(), Some("cli-hkey"));
        assert_eq!(auth.login, Some(Credentials::new("cli-user", password)));
    }

    #[test]
    fn environment_beats_config() {
        let mut settings = settings(Path::new("/tmp/ranki-env"));
        settings.sync.username = Some(String::from("config-user"));
        let password = settings.paths.collection.display().to_string();
        let env = SyncEnv {
            username: Some(String::from("env-user")),
            password: Some(password.clone()),
            hkey: Some(String::from("env-hkey")),
        };
        let auth = super::load_auth_with(
            &settings,
            &env,
            &CliSyncOverrides::default(),
            Some(String::from("config-hkey")),
        )
        .unwrap();
        assert_eq!(auth.host_key.as_deref(), Some("env-hkey"));
        assert_eq!(auth.login, Some(Credentials::new("env-user", password)));
    }

    #[test]
    fn no_credentials_are_skipped() {
        let template = settings(Path::new("/tmp/ranki-env"));
        let env = SyncEnv {
            username: None,
            password: None,
            hkey: None,
        };
        assert!(load_auth(&template, &env).is_none());
        let auth = SyncAuth {
            host_key: None,
            login: None,
        };
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        let mut transport = MockTransport::new();
        assert_eq!(
            sync_once(TransportRef(&mut transport), &settings, Some(&auth))
                .unwrap(),
            SyncOutcome::Disabled
        );
        assert_eq!(transport.request_count(), 0);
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

    #[cfg(unix)]
    #[test]
    fn invalid_key_file_turns_auto_sync_off() {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = settings(directory.path());
        let path = directory.path().join("hkey");
        fs::write(&path, "not a key\nsecond line\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        settings.sync.hkey_file = Some(path);

        let (auth, automatic) = credentials_for(
            &settings,
            false,
            || SyncEnv {
                username: None,
                password: None,
                hkey: None,
            },
            || true,
        );
        assert!(auth.is_none());
        assert!(!automatic);
    }

    #[test]
    fn environment_key_keeps_auto_sync_with_unusable_config_key_file() {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = settings(directory.path());
        settings.sync.enabled = true;
        settings.sync.auto = true;
        settings.sync.hkey_file = Some(directory.path().join("missing-hkey"));

        let (auth, automatic) = credentials_for(
            &settings,
            false,
            || SyncEnv {
                username: None,
                password: None,
                hkey: Some(String::from("env-hkey")),
            },
            || false,
        );
        assert!(
            auth.as_ref()
                .is_some_and(|credentials| credentials.host_key.as_deref()
                    == Some("env-hkey"))
        );
        assert!(automatic);

        let (auth, automatic) = credentials_for(
            &settings,
            false,
            || SyncEnv {
                username: None,
                password: None,
                hkey: None,
            },
            || false,
        );
        assert!(auth.is_none());
        assert!(!automatic);
    }

    #[cfg(unix)]
    #[test]
    fn missing_key_file_turns_auto_sync_off() {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = settings(directory.path());
        settings.sync.hkey_file = Some(directory.path().join("missing"));

        let (auth, automatic) = credentials_for(
            &settings,
            false,
            || SyncEnv {
                username: None,
                password: None,
                hkey: None,
            },
            || true,
        );
        assert!(auth.is_none());
        assert!(!automatic);
    }

    #[test]
    fn data_paths_keep_sync_state_inside_the_app_directory() {
        let paths = ranki_model::DataPaths::new("/data/ranki");
        assert_eq!(
            paths.sync_state,
            PathBuf::from("/data/ranki/ranki-sync.json")
        );
        assert_eq!(
            paths.collection,
            PathBuf::from("/data/ranki/collection.anki2")
        );
    }

    #[test]
    fn stored_host_key_enables_automatic_sync() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        assert!(!super::has_stored_key(&settings));
        seed_state(&settings);
        assert!(super::has_stored_key(&settings));
    }

    #[test]
    fn disabled_sync_does_not_read_credentials_or_state() {
        let mut template = settings(Path::new("/tmp/ranki-disabled"));
        template.sync.enabled = false;
        let env_reads = Cell::new(0);
        let state_reads = Cell::new(0);
        let (auth, automatic) = credentials_for(
            &template,
            false,
            || {
                env_reads.set(env_reads.get() + 1);
                SyncEnv {
                    username: Some(String::from("alice")),
                    password: Some(String::from("secret")),
                    hkey: None,
                }
            },
            || {
                state_reads.set(state_reads.get() + 1);
                true
            },
        );
        assert!(auth.is_none());
        assert!(!automatic);
        assert_eq!(env_reads.get(), 0);
        assert_eq!(state_reads.get(), 0);
    }

    #[test]
    fn auto_sync_reads_state_only_without_supplied_credentials() {
        let template = settings(Path::new("/tmp/ranki-auto"));
        let env_reads = Cell::new(0);
        let state_reads = Cell::new(0);
        let (auth, automatic) = credentials_for(
            &template,
            false,
            || {
                env_reads.set(env_reads.get() + 1);
                SyncEnv {
                    username: None,
                    password: None,
                    hkey: Some(String::from("env-hkey")),
                }
            },
            || {
                state_reads.set(state_reads.get() + 1);
                false
            },
        );
        assert!(auth.is_some());
        assert!(automatic);
        assert_eq!(env_reads.get(), 1);
        assert_eq!(state_reads.get(), 0);

        let state_reads = Cell::new(0);
        let (auth, automatic) = credentials_for(
            &template,
            false,
            || SyncEnv {
                username: None,
                password: None,
                hkey: None,
            },
            || {
                state_reads.set(state_reads.get() + 1);
                true
            },
        );
        assert!(auth.is_none());
        assert!(automatic);
        assert_eq!(state_reads.get(), 1);
    }

    #[test]
    fn manual_sync_never_starts_an_automatic_round_trip() {
        let template = settings(Path::new("/tmp/ranki-manual"));
        let state_reads = Cell::new(0);
        let (auth, automatic) = credentials_for(
            &template,
            true,
            || SyncEnv {
                username: Some(String::from("alice")),
                password: Some(String::from("secret")),
                hkey: None,
            },
            || {
                state_reads.set(state_reads.get() + 1);
                true
            },
        );
        assert!(auth.is_some());
        assert!(!automatic);
        assert_eq!(state_reads.get(), 0);
    }
}
