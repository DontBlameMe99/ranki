//! Sync transports: the lazily built HTTP client and the adapters over it.

use std::time::Duration;

use ranki_model::Config;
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
