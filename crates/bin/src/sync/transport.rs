//! Sync transports: the lazily built HTTP client and the adapters over it.

use std::time::Duration;

use ranki_sync::HttpTransport;
use ranki_sync::RetryPolicy;
use ranki_sync::SyncResponse;
use ranki_sync::SyncTransport;
use ranki_sync::TransportConfig;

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

/// HTTP transport with the configured retry settings, built lazily.
#[must_use]
pub(crate) fn lazy_http_transport(
    settings: &ranki_model::Settings,
) -> LazyTransport<HttpTransport> {
    let retry_policy = RetryPolicy {
        retries: settings.sync.retries,
        backoff: Duration::from_millis(settings.sync.backoff_ms),
    };
    let transport = TransportConfig {
        retry_policy,
        ..TransportConfig::default()
    };
    let endpoint = settings
        .sync
        .endpoint
        .clone()
        .unwrap_or_else(|| ranki_sync::DEFAULT_ENDPOINT.to_owned());
    LazyTransport::new(
        move || HttpTransport::with_config(endpoint.clone(), transport),
        retry_policy,
    )
}

impl<T: SyncTransport> SyncTransport for LazyTransport<T> {
    fn call(
        &mut self,
        method: ranki_sync::SyncMethod,
        body: &[u8],
    ) -> ranki_sync::Result<SyncResponse> {
        self.transport().call(method, body)
    }

    fn set_endpoint(&mut self, endpoint: &str) -> ranki_sync::Result<()> {
        self.transport().set_endpoint(endpoint)
    }

    fn set_host_key(&mut self, key: &str) {
        self.transport().set_host_key(key);
    }

    fn retry_policy(&self) -> RetryPolicy {
        self.retry_policy
    }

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
    fn call(
        &mut self,
        method: ranki_sync::SyncMethod,
        body: &[u8],
    ) -> ranki_sync::Result<SyncResponse> {
        self.0.call(method, body)
    }

    fn set_endpoint(&mut self, endpoint: &str) -> ranki_sync::Result<()> {
        self.0.set_endpoint(endpoint)
    }

    fn set_host_key(&mut self, key: &str) {
        self.0.set_host_key(key);
    }

    fn retry_policy(&self) -> RetryPolicy {
        self.0.retry_policy()
    }

    fn media_download_worker(
        &self,
    ) -> Option<Box<dyn ranki_sync::SyncTransport>> {
        self.0.media_download_worker()
    }
}
