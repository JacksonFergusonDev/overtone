use clap::{Args, Subcommand, ValueEnum};
use overtone_core::CoreError;
use overtone_core::health::{self, HealthFinding};
use overtone_core::library::{HealthCategory, HealthSeverity, Library};
use serde::Serialize;

use super::named;
use crate::output::{Output, table};

#[derive(Debug, Args)]
pub struct HealthArgs {
    /// Recheck current library evidence and record a trend point.
    #[arg(long)]
    refresh: bool,
    #[arg(long, value_parser = named(HealthCategory::ALL.map(HealthCategory::as_str), HealthCategory::parse))]
    category: Option<HealthCategory>,
    #[arg(long, value_parser = named(HealthSeverity::ALL.map(HealthSeverity::as_str), HealthSeverity::parse))]
    severity: Option<HealthSeverity>,
    #[arg(long, value_enum, default_value = "open")]
    status: ReviewState,
    /// Search the finding, track, or path.
    #[arg(long)]
    search: Option<String>,
    #[command(subcommand)]
    review: Option<Review>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ReviewState {
    Open,
    Dismissed,
    All,
}

#[derive(Debug, Subcommand)]
enum Review {
    /// Dismiss one or more findings by their IDs.
    Dismiss {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Reopen one or more dismissed findings by their IDs.
    Restore {
        #[arg(required = true)]
        ids: Vec<String>,
    },
}

#[derive(Serialize)]
struct ReviewResult {
    updated: usize,
}

pub fn run(library: &Library, args: &HealthArgs, out: &Output) -> Result<(), CoreError> {
    if let Some(review) = &args.review {
        let (ids, dismissed) = match review {
            Review::Dismiss { ids } => (ids, true),
            Review::Restore { ids } => (ids, false),
        };
        let updated = library.review_health_findings(ids, dismissed)?;
        out.emit(&ReviewResult { updated }, || {
            println!("Updated {updated} finding(s).");
        });
        return Ok(());
    }

    let mut report = health::report(library, args.refresh)?;
    let query = args.search.as_deref().map(str::to_lowercase);
    report
        .findings
        .retain(|finding| matches(args, query.as_deref(), finding));
    out.emit(&report, || {
        if report.findings.is_empty() {
            println!("No findings match.");
        } else {
            let mut results = table(&["ID", "Category", "Severity", "Finding", "Track or vibe"]);
            for finding in &report.findings {
                results.add_row([
                    &finding.id,
                    finding.category.as_str(),
                    finding.severity.as_str(),
                    &format!("{}\n{}", finding.title, finding.detail),
                    &finding.subject,
                ]);
            }
            println!("{results}");
        }
        if let Some(latest) = report.snapshots.last() {
            println!("Trend points: {}", report.snapshots.len());
            let mut counts = table(&[
                "Category",
                "Open at last refresh",
                "Dismissed at last refresh",
            ]);
            for count in &latest.counts {
                counts.add_row([
                    count.category.as_str().to_owned(),
                    count.open.to_string(),
                    count.dismissed.to_string(),
                ]);
            }
            println!("{counts}");
        }
    });
    Ok(())
}

fn matches(args: &HealthArgs, query: Option<&str>, finding: &HealthFinding) -> bool {
    let status = match args.status {
        ReviewState::Open => !finding.dismissed,
        ReviewState::Dismissed => finding.dismissed,
        ReviewState::All => true,
    };
    status
        && args
            .category
            .is_none_or(|category| category == finding.category)
        && args
            .severity
            .is_none_or(|severity| severity == finding.severity)
        && query.is_none_or(|query| {
            [&finding.subject, &finding.title, &finding.detail]
                .into_iter()
                .map(String::as_str)
                .chain(finding.path.as_deref())
                .any(|value| value.to_lowercase().contains(query))
        })
}
