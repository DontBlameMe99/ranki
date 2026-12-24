#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
//! Minimal `AnkiWeb` v11 sync. Requests and responses are raw zstd-framed bytes.
//! Both-changed syncs merge by replaying one side's changed rows onto the other:
//! deletion wins over edit, and the later modification wins otherwise.
//! Credentials are never persisted. The state file holds only the host key and sync
//! metadata, mode 0600 on Unix.

mod client;
mod db;
mod error;
mod media;
mod media_db;
mod merge;
mod mock;
mod state;
mod transport;
mod wire;

pub use client::{
    Credentials, MediaProgress, MediaProgressFn, RemoteStatus,
    StagedCollection, SyncClient, SyncOutcome, SyncPaths, SyncedCollection,
};
pub use error::{Result, SyncError};
pub use media::safe_media_name;
pub use mock::{MockResponse, MockTransport, RecordedRequest};
pub use state::{SyncState, clear_host_key, set_endpoint, set_host_key};
pub use transport::{
    DEFAULT_ENDPOINT, HttpTransport, RetryPolicy, SyncMethod, SyncTransport,
    TransportConfig,
};
pub use wire::SyncResponse;

#[cfg(test)]
mod tests;
