#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        unused_mut,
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
//! Headless benchmark harness for every Ranki surface.

mod measure;

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use measure::BenchError;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ranki-bench: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), BenchError> {
    let mut args = env::args_os().skip(1);
    let command = args.next().ok_or_else(|| {
        BenchError::Message(
            "usage: ranki-bench measure --out REPORT.json".to_owned(),
        )
    })?;
    if command != "measure" {
        return Err(BenchError::Message(format!(
            "unknown command: {}",
            command.to_string_lossy()
        )));
    }
    let mut output: Option<PathBuf> = None;
    while let Some(argument) = args.next() {
        if argument != "--out" {
            return Err(BenchError::Message(format!(
                "unknown argument: {}",
                argument.to_string_lossy()
            )));
        }
        let value = args.next().ok_or_else(|| {
            BenchError::Message("--out needs a path".to_owned())
        })?;
        output = Some(PathBuf::from(value));
    }
    let path = output
        .ok_or_else(|| BenchError::Message("missing --out".to_owned()))?;
    let report = measure::run()?;
    let text = serde_json::to_string_pretty(&report)?;
    fs::write(&path, format!("{text}\n"))?;
    println!(
        "Wrote {} workloads to {}",
        report.results.len(),
        path.display()
    );
    Ok(())
}
