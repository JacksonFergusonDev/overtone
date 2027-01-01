//! Output helpers that keep `--json` stdout clean.

use std::cell::Cell;
use std::process::ExitCode;

use comfy_table::presets::UTF8_FULL_CONDENSED;
use comfy_table::{ContentArrangement, Table};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use overtone_core::CoreError;
use serde::Serialize;

pub struct Output {
    json: bool,
    /// Set by [`Output::finish_batch`].
    nothing_succeeded: Cell<bool>,
}

impl Output {
    pub fn new(json: bool) -> Self {
        Self {
            json,
            nothing_succeeded: Cell::new(false),
        }
    }

    pub fn is_json(&self) -> bool {
        self.json
    }

    /// Prints `value` as JSON in JSON mode, otherwise runs `human`.
    pub fn emit<T: Serialize>(&self, value: &T, human: impl FnOnce()) {
        if self.json {
            println!(
                "{}",
                serde_json::to_string_pretty(value).expect("output types serialize")
            );
        } else {
            human();
        }
    }

    /// A bar on stderr counting to `len`, for work reported item by item.
    /// Hidden in JSON mode. Pass `None` when the total comes with the first
    /// report.
    pub fn progress(&self, label: &str, len: Option<u64>) -> ProgressBar {
        let bar = if self.json {
            ProgressBar::hidden()
        } else {
            ProgressBar::with_draw_target(len, ProgressDrawTarget::stderr())
        };
        bar.set_style(progress_style(label));
        bar
    }

    /// Settles the exit code of a command that works through several items.
    /// It fails only when some were tried and none succeeded. Leave out of
    /// both counts what was skipped, such as items already done, and don't
    /// call this for a preview. The report, already printed, names each
    /// failure.
    pub fn finish_batch(&self, succeeded: usize, failed: usize) {
        self.nothing_succeeded.set(succeeded == 0 && failed > 0);
    }

    /// The exit code of a command that returned no error.
    pub fn exit_code(&self) -> ExitCode {
        if self.nothing_succeeded.get() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    }

    pub fn error(&self, err: &CoreError) {
        if self.json {
            let payload = serde_json::json!({
                "error": { "code": err.code(), "message": err.to_string() }
            });
            println!("{payload}");
        } else {
            eprintln!("error: {err}");
        }
    }
}

/// The look of [`Output::progress`], for changing a bar's label partway.
pub fn progress_style(label: &str) -> ProgressStyle {
    ProgressStyle::with_template(&format!("{label} {{wide_bar}} {{pos}}/{{len}} {{eta}}"))
        .expect("valid template")
}

/// A table sized to the terminal, with the house style.
pub fn table(header: &[&str]) -> Table {
    let mut table = Table::new();
    table
        .load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(header.iter().copied());
    table
}

/// `value` or an empty cell.
pub fn or_blank<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(String::new, |v| v.to_string())
}
