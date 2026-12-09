//! Sync transports: the lazily built HTTP client and the adapters over it.

use std::time::Duration;

use ranki_model::Config;
use ranki_sync::HttpTransport;
use ranki_sync::RetryPolicy;
use ranki_sync::SyncResponse;
use ranki_sync::SyncTransport;
use ranki_sync::TransportConfig;

#[cfg(test)]
use ranki_sync::MockTransport;
#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use std::sync::Mutex;

/// Transport that builds its HTTP client on the first sync request.
pub(crate) struct LazyTransport<T> {
    factory: Box<dyn FnMut() -> T + Send>,
    transport: Option<T>,
    retry_policy: RetryPolicy,
}

impl<T> LazyTransport<T> {
    fn new(
        factory: impl FnMut() -> T + Send + 'static,
        retry_policy: RetryPolicy,
    ) -> Self {
        Self {
            factory: Box::new(factory),
            transport: None,
            retry_policy,
        }
    }

    fn transport(&mut self) -> &mut T {
        let factory = &mut self.factory;
        self.transport.get_or_insert_with(factory)
    }
}

macro_rules! forward_sync_transport {
    ($receiver:ident, $inner:expr, $retry_policy:expr) => {
        fn host_key(
            &mut $receiver,
            body: &[u8],
        ) -> ranki_sync::Result<SyncResponse> {
            $inner.host_key(body)
        }

        fn meta(
            &mut $receiver,
            body: &[u8],
        ) -> ranki_sync::Result<SyncResponse> {
            $inner.meta(body)
        }

        fn upload(
            &mut $receiver,
            body: &[u8],
        ) -> ranki_sync::Result<SyncResponse> {
            $inner.upload(body)
        }

        fn download(
            &mut $receiver,
            body: &[u8],
        ) -> ranki_sync::Result<SyncResponse> {
            $inner.download(body)
        }

        fn media_begin(
            &mut $receiver,
            body: &[u8],
        ) -> ranki_sync::Result<SyncResponse> {
            $inner.media_begin(body)
        }

        fn media_changes(
            &mut $receiver,
            body: &[u8],
        ) -> ranki_sync::Result<SyncResponse> {
            $inner.media_changes(body)
        }

        fn media_upload(
            &mut $receiver,
            body: &[u8],
        ) -> ranki_sync::Result<SyncResponse> {
            $inner.media_upload(body)
        }

        fn media_download(
            &mut $receiver,
            body: &[u8],
        ) -> ranki_sync::Result<SyncResponse> {
            $inner.media_download(body)
        }

        fn set_endpoint(
            &mut $receiver,
            endpoint: &str,
        ) -> ranki_sync::Result<()> {
            $inner.set_endpoint(endpoint)
        }

        fn set_host_key(&mut $receiver, key: &str) {
            $inner.set_host_key(key);
        }

        fn retry_policy(&$receiver) -> RetryPolicy {
            $retry_policy
        }
    };
}

/// HTTP transport with the configured retry settings, built lazily.
#[must_use]
pub(crate) fn lazy_http_transport(
    config: &Config,
) -> LazyTransport<HttpTransport> {
    let retry_policy = RetryPolicy {
        retries: config.sync.retries,
        backoff: Duration::from_millis(config.sync.backoff_ms),
    };
    let transport = TransportConfig {
        retry_policy,
        ..TransportConfig::default()
    };
    LazyTransport::new(
        move || {
            HttpTransport::with_config(ranki_sync::DEFAULT_ENDPOINT, transport)
        },
        retry_policy,
    )
}

impl<T: SyncTransport> SyncTransport for LazyTransport<T> {
    forward_sync_transport!(self, self.transport(), self.retry_policy);

    fn media_download_worker(
        &self,
    ) -> Option<Box<dyn ranki_sync::SyncTransport>> {
        self.transport
            .as_ref()
            .and_then(SyncTransport::media_download_worker)
    }
}

/// Adapts an injected transport to the generic sync client.
pub(crate) struct TransportRef<'a>(pub &'a mut dyn SyncTransport);

impl SyncTransport for TransportRef<'_> {
    forward_sync_transport!(self, self.0, self.0.retry_policy());

    fn media_download_worker(
        &self,
    ) -> Option<Box<dyn ranki_sync::SyncTransport>> {
        self.0.media_download_worker()
    }
}

#[cfg(test)]
#[derive(Clone)]
struct SharedMock(Arc<Mutex<MockTransport>>);

#[cfg(test)]
impl SyncTransport for SharedMock {
    forward_sync_transport!(
        self,
        self.0.lock().unwrap(),
        self.0.lock().unwrap().retry_policy()
    );
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use ranki_sync::MockResponse;
    use ranki_sync::MockTransport;
    use ranki_sync::RetryPolicy;
    use ranki_sync::SyncMethod;
    use ranki_sync::SyncTransport;

    use super::LazyTransport;
    use super::SharedMock;
    use super::lazy_http_transport;

    #[test]
    fn lazy_http_transport_reports_the_configured_retry_policy() {
        let mut config = ranki_model::Config::default();
        config.sync.retries = 5;
        config.sync.backoff_ms = 250;
        let transport = lazy_http_transport(&config);
        let policy = transport.retry_policy();
        assert_eq!(policy.retries, 5);
        assert_eq!(policy.backoff, Duration::from_millis(250));
    }

    #[test]
    fn lazy_transport_builds_once_and_forwards_every_request() {
        let mock = MockTransport::new()
            .with_response(SyncMethod::HostKey, MockResponse::error(200, "ok"))
            .with_response(SyncMethod::Meta, MockResponse::error(200, "ok"))
            .with_response(SyncMethod::Upload, MockResponse::error(200, "ok"))
            .with_response(
                SyncMethod::Download,
                MockResponse::error(200, "ok"),
            );
        let shared = Arc::new(Mutex::new(mock));
        let builds = Arc::new(AtomicUsize::new(0));
        let stored = Arc::clone(&shared);
        let counter = Arc::clone(&builds);
        let policy = RetryPolicy {
            retries: 4,
            backoff: Duration::ZERO,
        };
        let mut transport = LazyTransport::new(
            move || {
                counter.fetch_add(1, Ordering::Relaxed);
                SharedMock(Arc::clone(&stored))
            },
            policy,
        );
        assert_eq!(transport.retry_policy(), policy);
        assert_eq!(builds.load(Ordering::Relaxed), 0);
        transport.set_endpoint("https://example.invalid/").unwrap();
        transport.set_host_key("key");
        transport.host_key(b"host-key").unwrap();
        transport.meta(b"meta").unwrap();
        transport.upload(b"upload").unwrap();
        transport.download(b"download").unwrap();
        assert_eq!(builds.load(Ordering::Relaxed), 1);
        drop(transport);
        let mock = shared.lock().unwrap();
        assert_eq!(mock.request_count(), 4);
        let methods: Vec<SyncMethod> = mock
            .requests()
            .iter()
            .map(|request| request.method)
            .collect();
        assert_eq!(
            methods,
            [
                SyncMethod::HostKey,
                SyncMethod::Meta,
                SyncMethod::Upload,
                SyncMethod::Download
            ]
        );
        for request in mock.requests() {
            assert_eq!(request.endpoint, "https://example.invalid/");
            assert_eq!(request.host_key, "key");
        }
    }
}
