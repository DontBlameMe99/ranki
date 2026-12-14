pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const COMMIT: &str = env!("RANKI_COMMIT");

pub const SOURCE: &str = env!("CARGO_PKG_REPOSITORY");

pub const ISSUES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new");

#[must_use]
pub fn release() -> String {
    format!("{SOURCE}/releases/tag/v{VERSION}")
}

#[must_use]
pub fn commit() -> Option<String> {
    (COMMIT != "unknown").then(|| format!("{SOURCE}/commit/{COMMIT}"))
}
