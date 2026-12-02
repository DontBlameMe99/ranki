//! The release version and the commit it was built from, shown in Settings.

/// The workspace version the window was built from.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The short commit the window was built from, or `unknown` when the build
/// had no checkout to read it from.
pub const COMMIT: &str = env!("RANKI_COMMIT");

/// The repository this build came from.
pub const SOURCE: &str = env!("CARGO_PKG_REPOSITORY");

/// Where to report a bug or ask for a change.
pub const ISSUES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new");

/// The release page of the version this window was built from.
#[must_use]
pub fn release() -> String {
    format!("{SOURCE}/releases/tag/v{VERSION}")
}

/// The commit page of the checkout this window was built from, or `None` when
/// the build had no checkout to read it from.
#[must_use]
pub fn commit() -> Option<String> {
    (COMMIT != "unknown").then(|| format!("{SOURCE}/commit/{COMMIT}"))
}
