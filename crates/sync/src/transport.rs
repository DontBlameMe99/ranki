use crate::error::{Result, SyncError};
use crate::wire::{MAX_COLLECTION_BYTES, SYNC_VERSION};
use http::HeaderMap;
use http::Uri;
use rand::distr::{Alphanumeric, SampleString as _};
use std::env::consts;
use std::fmt;
use std::time::Duration;
use ureq::Agent;

/// Default `AnkiWeb` endpoint.
pub const DEFAULT_ENDPOINT: &str = "https://sync.ankiweb.net/";

/// Platform token used in `AnkiWeb` client identifiers.
pub const SYNC_PLATFORM: &str = consts::OS;

/// Client identifier sent in the `anki-sync` header.
#[must_use]
pub fn client_version() -> String {
    format!("ranki,0.1.0,1,{SYNC_PLATFORM}")
}

/// Client version reported in `sync/meta`. `AnkiWeb` rejects a `cv` value that
/// does not follow Anki's `anki,<version>,<platform>` shape.
#[must_use]
pub fn meta_client_version() -> String {
    format!("anki,ranki-0.1.0,{SYNC_PLATFORM}")
}

/// Header that carries the uncompressed response length.
pub const ORIGINAL_SIZE_HEADER: &str = "anki-original-size";

/// Length of the random session key sent in the `anki-sync` header.
const SESSION_KEY_LEN: usize = 11;

/// The collection and media endpoints used by this crate.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum SyncMethod {
    /// Exchange username and password for a host key.
    HostKey,
    /// Read remote collection metadata.
    Meta,
    /// Replace the remote collection with the local one.
    Upload,
    /// Replace the local collection with the remote one.
    Download,
    /// Begin a media download session.
    MediaBegin,
    /// Read the remote media manifest changes.
    MediaChanges,
    /// Upload a batch of media files and deletions.
    MediaUpload,
    /// Download a batch of media files.
    MediaDownload,
}

impl fmt::Display for SyncMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::HostKey => "sync/hostKey",
            Self::Meta => "sync/meta",
            Self::Upload => "sync/upload",
            Self::Download => "sync/download",
            Self::MediaBegin => "msync/begin",
            Self::MediaChanges => "msync/mediaChanges",
            Self::MediaUpload => "msync/uploadChanges",
            Self::MediaDownload => "msync/downloadFiles",
        };
        formatter.write_str(name)
    }
}

/// Raw response returned by a transport.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response headers, looked up case-insensitively.
    pub headers: HeaderMap,
    /// Raw response bytes, normally a zstd frame.
    pub body: Vec<u8>,
}

impl SyncResponse {
    /// Return a header value by name, case-insensitively.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }
}

/// Bounded retry settings used by [`SyncClient`](crate::SyncClient).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Number of retries after the first attempt.
    pub retries: u8,
    /// Delay before the first retry, increased linearly for later retries.
    pub backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            retries: 2,
            backoff: Duration::from_secs(1),
        }
    }
}

/// Timeouts and size limits used by [`HttpTransport`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransportConfig {
    /// TCP and TLS connection timeout.
    pub connect_timeout: Duration,
    /// Per-read and per-write timeout.
    pub io_timeout: Duration,
    /// Total budget for one request.
    pub total_timeout: Duration,
    /// Retry settings reported to the client.
    pub retry_policy: RetryPolicy,
    /// Maximum compressed response body.
    pub max_response_bytes: u64,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            io_timeout: Duration::from_secs(30),
            total_timeout: Duration::from_secs(120),
            retry_policy: RetryPolicy::default(),
            max_response_bytes: MAX_COLLECTION_BYTES,
        }
    }
}

/// Object-safe boundary between the sync state machine and HTTP.
///
/// Every method accepts an already framed zstd body. Responses keep their raw
/// bytes and status headers so the client can decompress and validate them.
pub trait SyncTransport: Send {
    /// Call `sync/hostKey`.
    ///
    /// # Errors
    ///
    /// Returns a transport error on a network or HTTP failure.
    fn host_key(&mut self, body: &[u8]) -> Result<SyncResponse>;
    /// Call `sync/meta`.
    ///
    /// # Errors
    ///
    /// Returns a transport error on a network or HTTP failure.
    fn meta(&mut self, body: &[u8]) -> Result<SyncResponse>;
    /// Call `sync/upload`.
    ///
    /// # Errors
    ///
    /// Returns a transport error on a network or HTTP failure.
    fn upload(&mut self, body: &[u8]) -> Result<SyncResponse>;
    /// Call `sync/download`.
    ///
    /// # Errors
    ///
    /// Returns a transport error on a network or HTTP failure.
    fn download(&mut self, body: &[u8]) -> Result<SyncResponse>;
    /// Call `msync/begin`.
    ///
    /// # Errors
    ///
    /// Returns a transport error on a network or HTTP failure.
    fn media_begin(&mut self, body: &[u8]) -> Result<SyncResponse>;
    /// Call `msync/mediaChanges`.
    ///
    /// # Errors
    ///
    /// Returns a transport error on a network or HTTP failure.
    fn media_changes(&mut self, body: &[u8]) -> Result<SyncResponse>;
    /// Call `msync/uploadChanges`.
    ///
    /// # Errors
    ///
    /// Returns a transport error on a network or HTTP failure.
    fn media_upload(&mut self, body: &[u8]) -> Result<SyncResponse>;
    /// Call `msync/downloadFiles`.
    ///
    /// # Errors
    ///
    /// Returns a transport error on a network or HTTP failure.
    fn media_download(&mut self, body: &[u8]) -> Result<SyncResponse>;

    /// Create an independent transport for a parallel media download worker.
    ///
    /// Returning `None` keeps media downloads sequential.
    fn media_download_worker(&self) -> Option<Box<dyn SyncTransport>> {
        None
    }

    /// Replace the endpoint after a server redirect.
    ///
    /// # Errors
    ///
    /// Returns an error when the endpoint is not a usable HTTPS URL.
    fn set_endpoint(&mut self, endpoint: &str) -> Result<()>;
    /// Replace the host key used in the `anki-sync` header.
    fn set_host_key(&mut self, key: &str);
    /// Retry settings for this transport.
    fn retry_policy(&self) -> RetryPolicy {
        RetryPolicy::default()
    }
}

impl<T: SyncTransport + ?Sized> SyncTransport for Box<T> {
    fn host_key(&mut self, body: &[u8]) -> Result<SyncResponse> {
        (**self).host_key(body)
    }

    fn meta(&mut self, body: &[u8]) -> Result<SyncResponse> {
        (**self).meta(body)
    }

    fn upload(&mut self, body: &[u8]) -> Result<SyncResponse> {
        (**self).upload(body)
    }

    fn download(&mut self, body: &[u8]) -> Result<SyncResponse> {
        (**self).download(body)
    }

    fn media_begin(&mut self, body: &[u8]) -> Result<SyncResponse> {
        (**self).media_begin(body)
    }

    fn media_changes(&mut self, body: &[u8]) -> Result<SyncResponse> {
        (**self).media_changes(body)
    }

    fn media_upload(&mut self, body: &[u8]) -> Result<SyncResponse> {
        (**self).media_upload(body)
    }

    fn media_download(&mut self, body: &[u8]) -> Result<SyncResponse> {
        (**self).media_download(body)
    }

    fn media_download_worker(&self) -> Option<Box<dyn SyncTransport>> {
        (**self).media_download_worker()
    }

    fn set_endpoint(&mut self, endpoint: &str) -> Result<()> {
        (**self).set_endpoint(endpoint)
    }

    fn set_host_key(&mut self, key: &str) {
        (**self).set_host_key(key);
    }

    fn retry_policy(&self) -> RetryPolicy {
        (**self).retry_policy()
    }
}

/// Blocking `AnkiWeb` v11 transport.
#[derive(Clone)]
pub struct HttpTransport {
    agent: Agent,
    endpoint: String,
    host_key: String,
    client_version: String,
    session_key: String,
    config: TransportConfig,
}

impl fmt::Debug for HttpTransport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HttpTransport")
            .field("endpoint", &self.endpoint)
            .field("host_key", &"<redacted>")
            .field("client_version", &self.client_version)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl Default for HttpTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpTransport {
    /// Build a transport for the default `AnkiWeb` endpoint.
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(DEFAULT_ENDPOINT, TransportConfig::default())
    }

    /// Build a transport with custom timeouts and retry settings.
    #[must_use]
    pub fn with_config(
        endpoint: impl Into<String>,
        config: TransportConfig,
    ) -> Self {
        let agent: Agent = Agent::config_builder()
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .timeout_connect(Some(config.connect_timeout))
            .timeout_per_read(Some(config.io_timeout))
            .timeout_per_write(Some(config.io_timeout))
            .timeout_global(Some(config.total_timeout))
            .build()
            .into();
        Self {
            agent,
            endpoint: endpoint.into(),
            host_key: String::new(),
            client_version: client_version(),
            session_key: session_key(),
            config,
        }
    }

    /// Use a different client identifier in the `anki-sync` header.
    #[must_use]
    pub fn with_client_version(
        mut self,
        client_version: impl Into<String>,
    ) -> Self {
        self.client_version = client_version.into();
        self
    }

    fn url(&self, method: SyncMethod) -> Result<Uri> {
        let endpoint = endpoint_uri(&self.endpoint)?;
        let path = format!("{}{method}", endpoint.path());
        let mut parts = endpoint.into_parts();
        parts.path_and_query =
            Some(path.parse().map_err(|_| invalid_endpoint())?);
        Uri::from_parts(parts).map_err(|_| invalid_endpoint())
    }

    fn anki_sync_header(&self) -> String {
        serde_json::json!({
            "v": SYNC_VERSION,
            "k": self.host_key,
            "c": self.client_version,
            "s": self.session_key,
        })
        .to_string()
    }

    fn request(&self, method: SyncMethod, body: &[u8]) -> Result<SyncResponse> {
        let url = self.url(method)?;
        let header = self.anki_sync_header();
        let response = self
            .agent
            .post(url)
            .header("anki-sync", header)
            .content_type("application/octet-stream")
            .send(body)
            .map_err(|error| map_connect_error(&error))?;
        let status = u16::from(response.status());
        let headers = response.headers().clone();
        let body = response
            .into_body()
            .with_config()
            .limit(self.config.max_response_bytes)
            .read_to_vec()
            .map_err(|error| map_response_error(&error))?;
        Ok(SyncResponse {
            status,
            headers,
            body,
        })
    }
}

impl SyncTransport for HttpTransport {
    fn host_key(&mut self, body: &[u8]) -> Result<SyncResponse> {
        self.request(SyncMethod::HostKey, body)
    }

    fn meta(&mut self, body: &[u8]) -> Result<SyncResponse> {
        self.request(SyncMethod::Meta, body)
    }

    fn upload(&mut self, body: &[u8]) -> Result<SyncResponse> {
        self.request(SyncMethod::Upload, body)
    }

    fn download(&mut self, body: &[u8]) -> Result<SyncResponse> {
        self.request(SyncMethod::Download, body)
    }

    fn media_begin(&mut self, body: &[u8]) -> Result<SyncResponse> {
        self.request(SyncMethod::MediaBegin, body)
    }

    fn media_changes(&mut self, body: &[u8]) -> Result<SyncResponse> {
        self.request(SyncMethod::MediaChanges, body)
    }

    fn media_upload(&mut self, body: &[u8]) -> Result<SyncResponse> {
        self.request(SyncMethod::MediaUpload, body)
    }

    fn media_download(&mut self, body: &[u8]) -> Result<SyncResponse> {
        self.request(SyncMethod::MediaDownload, body)
    }

    fn media_download_worker(&self) -> Option<Box<dyn SyncTransport>> {
        Some(Box::new(self.clone()))
    }

    fn set_endpoint(&mut self, endpoint: &str) -> Result<()> {
        self.endpoint = normalize_endpoint(endpoint)?;
        Ok(())
    }

    fn set_host_key(&mut self, key: &str) {
        key.clone_into(&mut self.host_key);
    }

    fn retry_policy(&self) -> RetryPolicy {
        self.config.retry_policy
    }
}

/// Normalize and validate an HTTPS endpoint.
///
/// # Errors
///
/// Returns an error when the endpoint is not a usable HTTPS URL.
pub fn normalize_endpoint(raw: &str) -> Result<String> {
    Ok(endpoint_uri(raw)?.to_string())
}

fn endpoint_uri(raw: &str) -> Result<Uri> {
    let endpoint = parse_endpoint(raw)?;
    if endpoint.path().ends_with('/') {
        return Ok(endpoint);
    }
    let path = format!("{}/", endpoint.path());
    let mut parts = endpoint.into_parts();
    parts.path_and_query = Some(path.parse().map_err(|_| invalid_endpoint())?);
    Uri::from_parts(parts).map_err(|_| invalid_endpoint())
}

fn parse_endpoint(raw: &str) -> Result<Uri> {
    let trimmed = raw.trim();
    if trimmed.contains('#') {
        return Err(invalid_endpoint());
    }
    let endpoint: Uri = trimmed.parse().map_err(|_| invalid_endpoint())?;
    if endpoint.scheme_str() != Some("https")
        || endpoint.authority().is_none()
        || endpoint.query().is_some()
    {
        return Err(invalid_endpoint());
    }
    Ok(endpoint)
}

fn invalid_endpoint() -> SyncError {
    SyncError::Network("invalid sync endpoint".to_owned())
}

/// Maps a failure that happened before the server answered.
///
/// The device could not reach `AnkiWeb`: no name resolved, no route was
/// available, or no connection was established in time. Callers treat this as
/// the expected offline case rather than as an error to report.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "ureq::Error is non-exhaustive and most variants mean the same thing"
)]
fn map_connect_error(error: &ureq::Error) -> SyncError {
    match error {
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::Io(_)
        | ureq::Error::Timeout(
            ureq::Timeout::Connect | ureq::Timeout::Resolve,
        ) => SyncError::Offline,
        ureq::Error::Timeout(_) => SyncError::Timeout,
        _ => SyncError::Network("http request failed".to_owned()),
    }
}

/// Maps a failure after the server answered, such as a dropped response body.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "ureq::Error is non-exhaustive and most variants mean the same thing"
)]
fn map_response_error(error: &ureq::Error) -> SyncError {
    match error {
        ureq::Error::Timeout(_) => SyncError::Timeout,
        ureq::Error::Io(io_error) => SyncError::Network(io_error.to_string()),
        _ => SyncError::Network("http request failed".to_owned()),
    }
}

fn session_key() -> String {
    Alphanumeric.sample_string(&mut rand::rng(), SESSION_KEY_LEN)
}

#[cfg(test)]
mod tests {
    use std::io;

    use proptest::collection::vec;
    use proptest::prelude::*;
    use proptest::sample::select;
    use proptest::string::string_regex;

    use super::*;

    /// URLs pinned against the wire bytes this transport sent before the
    /// endpoint was a URI type.
    #[test]
    fn requests_keep_their_wire_urls() -> Result<()> {
        let transport = HttpTransport::new();
        let expected = [
            (SyncMethod::HostKey, "https://sync.ankiweb.net/sync/hostKey"),
            (SyncMethod::Meta, "https://sync.ankiweb.net/sync/meta"),
            (SyncMethod::Upload, "https://sync.ankiweb.net/sync/upload"),
            (
                SyncMethod::Download,
                "https://sync.ankiweb.net/sync/download",
            ),
            (
                SyncMethod::MediaBegin,
                "https://sync.ankiweb.net/msync/begin",
            ),
            (
                SyncMethod::MediaChanges,
                "https://sync.ankiweb.net/msync/mediaChanges",
            ),
            (
                SyncMethod::MediaUpload,
                "https://sync.ankiweb.net/msync/uploadChanges",
            ),
            (
                SyncMethod::MediaDownload,
                "https://sync.ankiweb.net/msync/downloadFiles",
            ),
        ];
        for (method, url) in expected {
            assert_eq!(transport.url(method)?, url);
        }
        let mirror = HttpTransport::with_config(
            "https://mirror.example/anki",
            TransportConfig::default(),
        );
        assert_eq!(
            mirror.url(SyncMethod::Meta)?.to_string(),
            "https://mirror.example/anki/sync/meta"
        );
        Ok(())
    }

    #[test]
    fn anki_sync_header_keeps_its_wire_bytes() {
        let mut transport =
            HttpTransport::new().with_client_version("ranki,0.1.0,1,linux");
        transport.set_host_key("host-key");
        let expected = format!(
            "{{\"c\":\"ranki,0.1.0,1,linux\",\"k\":\"host-key\",\"s\":\"{}\",\"v\":11}}",
            transport.session_key
        );

        assert_eq!(transport.anki_sync_header(), expected);
    }

    #[test]
    fn a_failure_before_the_server_answers_is_offline() {
        for error in [
            ureq::Error::HostNotFound,
            ureq::Error::ConnectionFailed,
            ureq::Error::Io(io::Error::new(
                io::ErrorKind::NetworkUnreachable,
                "no route",
            )),
            ureq::Error::Io(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                "refused",
            )),
            ureq::Error::Timeout(ureq::Timeout::Connect),
            ureq::Error::Timeout(ureq::Timeout::Resolve),
        ] {
            assert_eq!(
                map_connect_error(&error),
                SyncError::Offline,
                "{error:?}"
            );
        }
    }

    #[test]
    fn a_slow_or_dropped_response_is_not_offline() {
        let read_timeout = ureq::Error::Timeout(ureq::Timeout::PerRead);
        assert_eq!(map_connect_error(&read_timeout), SyncError::Timeout);
        assert_eq!(map_response_error(&read_timeout), SyncError::Timeout);

        let dropped = ureq::Error::Io(io::Error::new(
            io::ErrorKind::ConnectionReset,
            "reset",
        ));
        assert!(matches!(
            map_response_error(&dropped),
            SyncError::Network(_)
        ));
        assert!(matches!(
            map_connect_error(&ureq::Error::Tls("bad certificate")),
            SyncError::Network(_)
        ));
    }
    #[test]
    fn endpoint_normalization_keeps_the_stored_string() -> Result<()> {
        assert_eq!(
            normalize_endpoint("https://sync.ankiweb.net/")?,
            "https://sync.ankiweb.net/"
        );
        assert_eq!(
            normalize_endpoint("https://sync.ankiweb.net")?,
            "https://sync.ankiweb.net/"
        );
        assert_eq!(
            normalize_endpoint("  https://sync.ankiweb.net/  ")?,
            "https://sync.ankiweb.net/"
        );
        assert_eq!(
            normalize_endpoint("https://mirror.example/anki")?,
            "https://mirror.example/anki/"
        );
        assert_eq!(
            normalize_endpoint("https://SYNC.AnkiWeb.NET/")?,
            "https://SYNC.AnkiWeb.NET/"
        );
        assert_eq!(
            normalize_endpoint("HTTPS://sync.ankiweb.net/")?,
            "https://sync.ankiweb.net/"
        );

        for invalid in [
            "http://sync.ankiweb.net/",
            "https://sync.ankiweb.net/?x=1",
            "https://sync.ankiweb.net/#f",
            "sync.ankiweb.net/",
        ] {
            assert!(normalize_endpoint(invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    // eedc23ee kept every wire byte when the endpoint became a URI type.
    // Normalizing twice must not keep changing the stored string, because
    // redirects feed the result straight back in.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn normalized_endpoints_are_fixed_points(
            scheme in select(vec!["https", "HTTPS", "HtTpS"]),
            host in string_regex("[a-zA-Z0-9]([a-zA-Z0-9.-]{0,28}[a-zA-Z0-9])?").unwrap(),
            port in select(vec!["", ":443", ":8443"]),
            segments in vec(string_regex("[a-zA-Z0-9_-]{1,8}").unwrap(), 0..3),
            trailing_slash in any::<bool>(),
            padded in any::<bool>(),
        ) {
            let path = if segments.is_empty() {
                String::new()
            } else {
                format!("/{}", segments.join("/"))
            };
            let slash = if trailing_slash { "/" } else { "" };
            let pad = if padded { "  " } else { "" };
            let raw = format!("{pad}{scheme}://{host}{port}{path}{slash}{pad}");
            let out = normalize_endpoint(&raw).expect("structured endpoint");
            prop_assert!(out.starts_with("https://"), "{}", out);
            prop_assert!(out.ends_with('/'), "{}", out);
            prop_assert!(!out.contains('?'), "{}", out);
            prop_assert!(!out.contains('#'), "{}", out);
            prop_assert!(out.contains(&host), "{} in {}", host, out);
            prop_assert_eq!(normalize_endpoint(&out).ok(), Some(out));
        }

        #[test]
        fn any_accepted_endpoint_is_a_fixed_point(
            raw in (0u32..3, string_regex("[A-Za-z0-9:/?#.@_-]{0,40}").unwrap())
                .prop_map(|(kind, body)| match kind {
                    0 => body,
                    1 => format!("https://{body}"),
                    _ => format!("https://{body}/sync"),
                })
        ) {
            if let Ok(out) = normalize_endpoint(&raw) {
                prop_assert!(out.starts_with("https://"), "{}", out);
                prop_assert!(out.ends_with('/'), "{}", out);
                prop_assert!(!out.contains('?'), "{}", out);
                prop_assert!(!out.contains('#'), "{}", out);
                prop_assert_eq!(normalize_endpoint(&out).ok(), Some(out));
            }
            if raw.contains('#') {
                prop_assert!(normalize_endpoint(&raw).is_err(), "{}", raw);
            }
        }

        #[test]
        fn plain_http_endpoints_are_refused(
            scheme in select(vec!["http", "HTTP"]),
            host in string_regex("[a-zA-Z0-9]([a-zA-Z0-9.-]{0,28}[a-zA-Z0-9])?").unwrap(),
        ) {
            let raw = format!("{scheme}://{host}/");
            prop_assert!(normalize_endpoint(&raw).is_err(), "{}", raw);
        }
    }
}
