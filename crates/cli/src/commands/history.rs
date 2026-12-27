//! Play history imported from Serato. Every number comes from the same
//! report the app's History page shows.

use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};
use overtone_core::CoreError;
use overtone_core::library::Library;
use overtone_core::model::TrackId;
use overtone_core::play_history::{
    self, DEFINITIONS, History, HistoryDecision, HistoryImportStatus, HistoryQuery, HistorySources,
    HistoryTable, HistoryTotals, PlayRules, PlayedSet, PlayedSong, ReconciliationQuery, SetFilter,
    SetLabel, TimeZone, minimum,
};
use serde_json::json;

use crate::output::{Output, or_blank, table};

#[derive(Debug, Subcommand)]
pub enum HistoryCommand {
    /// Import play history from Serato. Serato's files are only read, and it
    /// can stay open.
    Import(ImportArgs),
    /// Show totals and what they say.
    Summary(QueryArgs),
    /// Review unmatched files, decisions and ranked library candidates.
    Reconcile(ReconcileArgs),
    /// Associate a history entry with a library track.
    Associate(DecisionArgs),
    /// Reject a candidate track for a history entry.
    Reject(DecisionArgs),
    /// Clear a manual association or rejection.
    ClearDecision(DecisionArgs),
    /// List played tracks, most played first.
    Tracks(ListArgs),
    /// List played artists, most played first.
    Artists(ListArgs),
    /// List sets, newest first.
    Sets(ListArgs),
    /// List tracks you play one after another, and how you move in key and
    /// BPM.
    Transitions(ListArgs),
    /// Show how much of each vibe you've played.
    Vibes(QueryArgs),
    /// Show one set in play order.
    Show(ShowArgs),
    /// Label a set, or clear its label. Ignored sets leave every statistic.
    Label(LabelArgs),
    /// Compare two periods or two sets.
    Compare(CompareArgs),
    /// Write a table as CSV, or the whole report as JSON, to stdout.
    Export(ExportArgs),
    /// Say what each statistic means and when it's shown.
    Definitions,
}

#[derive(Debug, Args)]
pub struct ReconcileArgs {
    /// Include files that already match automatically.
    #[arg(long)]
    all: bool,
    /// Find an imported artist, title or file path.
    #[arg(long, default_value = "")]
    search: String,
    /// How many source files to skip.
    #[arg(long, default_value_t = 0)]
    offset: usize,
    /// Maximum number of source files to show.
    #[arg(long, default_value_t = 25)]
    limit: usize,
}

#[derive(Debug, Args)]
pub struct DecisionArgs {
    /// Entry ID from "history reconcile".
    entry: i64,
    /// Overtone library track ID.
    track: i64,
}

#[derive(Debug, Args)]
pub struct ImportArgs {
    /// Serato DJ 4's master.sqlite, instead of the usual places.
    #[arg(long, value_name = "PATH")]
    serato_master: Option<PathBuf>,
    /// A _Serato_ folder with older history, instead of the usual places.
    /// Repeat for several.
    #[arg(long, value_name = "PATH")]
    serato_dir: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Sets {
    All,
    Gig,
    Practice,
    Mixed,
}

#[derive(Debug, Args)]
pub struct RuleArgs {
    /// Shortest time on deck that counts as a play, in seconds.
    #[arg(long, value_name = "SECONDS", default_value_t = PlayRules::default().min_seconds)]
    min_seconds: u32,
    /// Longest gap between loads in one set, in minutes.
    #[arg(long, value_name = "MINUTES", default_value_t = PlayRules::default().max_gap_minutes)]
    max_gap: u32,
    /// Fewest plays that make a set.
    #[arg(long, value_name = "PLAYS", default_value_t = PlayRules::default().min_set_plays)]
    min_plays: u32,
}

impl RuleArgs {
    fn rules(&self) -> PlayRules {
        PlayRules {
            min_seconds: self.min_seconds,
            max_gap_minutes: self.max_gap,
            min_set_plays: self.min_plays,
        }
    }
}

#[derive(Debug, Args)]
pub struct QueryArgs {
    /// First date to count, such as 2025-01-01.
    #[arg(long, value_name = "DATE")]
    since: Option<String>,
    /// Last date to count.
    #[arg(long, value_name = "DATE")]
    until: Option<String>,
    /// Which sets to count. Anything but "all" leaves out plays outside sets.
    #[arg(long, value_enum, default_value_t = Sets::All)]
    sets: Sets,
    #[command(flatten)]
    rules: RuleArgs,
}

impl QueryArgs {
    fn query(&self) -> HistoryQuery {
        HistoryQuery {
            rules: self.rules.rules(),
            sets: match self.sets {
                Sets::All => SetFilter::All,
                Sets::Gig => SetFilter::Gig,
                Sets::Practice => SetFilter::Practice,
                Sets::Mixed => SetFilter::Mixed,
            },
            from: self.since.clone(),
            to: self.until.clone(),
            set: None,
        }
    }
}

#[derive(Debug, Args)]
pub struct ListArgs {
    /// Most rows to show. 0 shows all.
    #[arg(long, default_value_t = 25)]
    limit: usize,
    #[command(flatten)]
    query: QueryArgs,
}

impl ListArgs {
    fn cut<T>(&self, mut rows: Vec<T>) -> Vec<T> {
        if self.limit > 0 {
            rows.truncate(self.limit);
        }
        rows
    }
}

#[derive(Debug, Args)]
pub struct ShowArgs {
    /// The set's number, from "history sets".
    set: i64,
    #[command(flatten)]
    rules: RuleArgs,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Label {
    Gig,
    Practice,
    Ignored,
    None,
}

#[derive(Debug, Args)]
pub struct LabelArgs {
    /// The set's number, from "history sets".
    set: i64,
    #[arg(value_enum)]
    label: Label,
    #[command(flatten)]
    rules: RuleArgs,
}

#[derive(Debug, Args)]
pub struct CompareArgs {
    /// A set's number, or a period such as 2024-01-01..2024-12-31.
    a: String,
    /// The set or period to compare it with.
    b: String,
    #[command(flatten)]
    rules: RuleArgs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    Csv,
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TableName {
    Entries,
    Plays,
    Sets,
    Tracks,
    Artists,
    Pairs,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    #[arg(long, value_enum, default_value_t = Format::Csv)]
    format: Format,
    /// Which table to write as CSV.
    #[arg(long, value_enum, default_value_t = TableName::Plays)]
    table: TableName,
    #[command(flatten)]
    query: QueryArgs,
}

fn name(song: &PlayedSong) -> String {
    match &song.artist {
        Some(artist) => format!("{artist} - {}", song.title),
        None => song.title.clone(),
    }
}

/// `12 of 48 (25%)`.
fn share(part: usize, whole: usize) -> String {
    if whole == 0 {
        return "none".to_owned();
    }
    format!(
        "{part} of {whole} ({})",
        percent(part as f64 / whole as f64)
    )
}

fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

fn hours(ms: i64) -> String {
    format!("{:.1} h", ms as f64 / 3_600_000.0)
}

fn pace(seconds: Option<f64>) -> String {
    seconds.map_or_else(String::new, |s| {
        format!("{}:{:02}", (s / 60.0).floor(), (s % 60.0).floor())
    })
}

fn label_name(label: Option<SetLabel>) -> &'static str {
    label.map_or("", SetLabel::as_str)
}

fn no_set(id: i64) -> CoreError {
    CoreError::PlayHistory(format!("there is no set {id}; list them with history sets"))
}

pub fn run(library: &Library, command: &HistoryCommand, out: &Output) -> Result<(), CoreError> {
    match command {
        HistoryCommand::Import(args) => return import(library, args, out),
        HistoryCommand::Definitions => {
            out.emit(&DEFINITIONS, || {
                for definition in DEFINITIONS {
                    println!("{}: {}", definition.name, definition.meaning);
                    println!("  Needs: {}", definition.minimum);
                }
            });
            return Ok(());
        }
        _ => {}
    }
    let history = History::load(library, TimeZone::system())?;
    match command {
        HistoryCommand::Import(_) | HistoryCommand::Definitions => Ok(()),
        HistoryCommand::Summary(args) => summary(library, &history, args, out),
        HistoryCommand::Reconcile(args) => {
            let page = history.reconciliation(&ReconciliationQuery {
                search: args.search.clone(),
                include_matched: args.all,
                offset: args.offset,
                limit: args.limit,
            });
            out.emit(&page, || {
                println!(
                    "Showing {} of {} history files.",
                    page.rows.len(),
                    page.total
                );
                for row in &page.rows {
                    let title = row
                        .title
                        .as_deref()
                        .or(row.file_name.as_deref())
                        .unwrap_or("Unknown title");
                    let artist = row
                        .artist
                        .as_deref()
                        .map_or_else(String::new, |artist| format!("{artist} · "));
                    println!(
                        "{}  {artist}{title}  ({} loads, {})",
                        row.entry_id,
                        row.loads,
                        row.method.as_str()
                    );
                    if let Some(path) = row.path.as_deref() {
                        println!("     {path}");
                    }
                    if let Some(size) = row.file_size {
                        println!("     {size} bytes");
                    }
                    if let Some(duration) = row.duration_ms {
                        println!("     {:.1} s", duration as f64 / 1000.0);
                    }
                    for candidate in &row.candidates {
                        println!(
                            "     {}  {}  ({:?}, {:?}, {:?}{})",
                            candidate.track_id.0,
                            candidate.path,
                            candidate.confidence,
                            candidate.evidence,
                            candidate.decision,
                            if candidate.missing {
                                ", file missing"
                            } else {
                                ""
                            }
                        );
                    }
                }
            });
            Ok(())
        }
        HistoryCommand::Associate(args) => {
            decide(library, &history, args, HistoryDecision::Associate, out)
        }
        HistoryCommand::Reject(args) => {
            decide(library, &history, args, HistoryDecision::Reject, out)
        }
        HistoryCommand::ClearDecision(args) => {
            decide(library, &history, args, HistoryDecision::Clear, out)
        }
        HistoryCommand::Tracks(args) => {
            let rows = args.cut(history.report(library, &args.query.query())?.tracks);
            out.emit(&rows, || {
                let mut table = table(&["Track", "Plays", "Sets", "First", "Last", "BPM", "Key"]);
                for row in &rows {
                    table.add_row([
                        name(&row.song),
                        row.plays.to_string(),
                        row.sets.to_string(),
                        row.first_date.clone(),
                        row.last_date.clone(),
                        or_blank(row.bpm),
                        or_blank(row.musical_key.as_ref()),
                    ]);
                }
                println!("{table}");
            });
            Ok(())
        }
        HistoryCommand::Artists(args) => {
            let rows = args.cut(history.report(library, &args.query.query())?.artists);
            out.emit(&rows, || {
                let mut table = table(&["Artist", "Plays", "Tracks", "Sets", "First", "Last"]);
                for row in &rows {
                    table.add_row([
                        row.artist.clone(),
                        row.plays.to_string(),
                        row.tracks.to_string(),
                        row.sets.to_string(),
                        row.first_date.clone(),
                        row.last_date.clone(),
                    ]);
                }
                println!("{table}");
            });
            Ok(())
        }
        HistoryCommand::Sets(args) => {
            let report = history.report(library, &args.query.query())?;
            let mut sets = report.sets;
            sets.extend(report.ignored_sets);
            sets.sort_by(|a, b| (&b.date, &b.start).cmp(&(&a.date, &a.start)));
            let rows = args.cut(sets);
            out.emit(&rows, || println!("{}", set_table(&rows)));
            Ok(())
        }
        HistoryCommand::Transitions(args) => transitions(library, &history, args, out),
        HistoryCommand::Vibes(args) => {
            let vibes = history.report(library, &args.query())?.vibes;
            out.emit(&vibes, || {
                let mut table = table(&["Vibe", "Played", "Plays"]);
                for vibe in &vibes.vibes {
                    table.add_row([
                        vibe.name.clone(),
                        if vibe.tracks < minimum::VIBE_TRACKS {
                            format!("{} of {}", vibe.played, vibe.tracks)
                        } else {
                            share(vibe.played, vibe.tracks)
                        },
                        vibe.plays.to_string(),
                    ]);
                }
                println!("{table}");
                println!(
                    "Whole library: {}",
                    share(vibes.library_played, vibes.library_tracks)
                );
            });
            Ok(())
        }
        HistoryCommand::Show(args) => show(&history, args, out),
        HistoryCommand::Label(args) => {
            let query = HistoryQuery {
                rules: args.rules.rules(),
                ..HistoryQuery::default()
            };
            let label = match args.label {
                Label::Gig => Some(SetLabel::Gig),
                Label::Practice => Some(SetLabel::Practice),
                Label::Ignored => Some(SetLabel::Ignored),
                Label::None => None,
            };
            play_history::label_set(library, &history, &query, args.set, label)?;
            out.emit(
                &json!({ "set": args.set, "label": label }),
                || match label {
                    Some(label) => println!("Set {} is now labeled {}.", args.set, label.as_str()),
                    None => println!("Set {} has no label now.", args.set),
                },
            );
            Ok(())
        }
        HistoryCommand::Compare(args) => compare(&history, args, out),
        HistoryCommand::Export(args) => {
            let query = args.query.query();
            if args.format == Format::Json || out.is_json() {
                let report = history.report(library, &query)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).expect("output types serialize")
                );
                return Ok(());
            }
            let table = match args.table {
                TableName::Entries => HistoryTable::Entries,
                TableName::Plays => HistoryTable::Plays,
                TableName::Sets => HistoryTable::Sets,
                TableName::Tracks => HistoryTable::Tracks,
                TableName::Artists => HistoryTable::Artists,
                TableName::Pairs => HistoryTable::Pairs,
            };
            print!("{}", history.csv(library, &query, table)?);
            Ok(())
        }
    }
}

fn decide(
    library: &Library,
    history: &History,
    args: &DecisionArgs,
    decision: HistoryDecision,
    out: &Output,
) -> Result<(), CoreError> {
    history.set_reconciliation_decision(library, args.entry, TrackId(args.track), decision)?;
    out.emit(
        &json!({ "entry": args.entry, "track": args.track, "decision": decision }),
        || {
            let action = match decision {
                HistoryDecision::Associate => "Linked",
                HistoryDecision::Reject => "Rejected",
                HistoryDecision::Clear => "Cleared the decision for",
            };
            println!(
                "{action} history entry {} and track {}.",
                args.entry, args.track
            );
        },
    );
    Ok(())
}

fn import(library: &Library, args: &ImportArgs, out: &Output) -> Result<(), CoreError> {
    let sources = if args.serato_master.is_none() && args.serato_dir.is_empty() {
        HistorySources::default_locations()?
    } else {
        HistorySources {
            serato_master: args.serato_master.clone(),
            serato_dirs: args.serato_dir.clone(),
        }
    };
    let report = play_history::import(library, &sources, play_history::now_millis())?;
    out.emit(&report, || {
        for source in &report.sources {
            match source.status {
                HistoryImportStatus::Imported | HistoryImportStatus::Unchanged => {
                    println!("{}: {} sessions", source.path, source.sessions);
                }
                HistoryImportStatus::NotFound => println!("{}: no play history", source.path),
                HistoryImportStatus::Failed => println!("{}: failed", source.path),
            }
            if let Some(message) = &source.message {
                println!("  {message}");
            }
        }
        println!(
            "Added {} sessions and {} entries, updated {} entries.",
            report.sessions_added, report.entries_added, report.entries_updated
        );
    });
    let count = |status| report.sources.iter().filter(|s| s.status == status).count();
    out.finish_batch(
        count(HistoryImportStatus::Imported),
        count(HistoryImportStatus::Failed),
    );
    Ok(())
}

fn set_table(rows: &[PlayedSet]) -> comfy_table::Table {
    let mut table = table(&[
        "Set", "Date", "Start", "Plays", "Playing", "Pace", "New", "Label",
    ]);
    for set in rows {
        table.add_row([
            set.id.to_string(),
            set.date.clone(),
            set.start.clone(),
            set.plays.to_string(),
            hours(set.playing_ms),
            pace(set.pace_seconds),
            format!("{} of {}", set.new_tracks, set.tracks),
            label_name(set.label).to_owned(),
        ]);
    }
    table
}

/// Whole hours, or halves below ten, because it's an estimate.
fn rough_hours(ms: i64) -> f64 {
    let hours = ms as f64 / 3_600_000.0;
    if hours < 10.0 {
        (hours * 2.0).round() / 2.0
    } else {
        hours.round()
    }
}

fn print_totals(totals: &HistoryTotals) {
    println!(
        "{} plays of {} tracks by {} artists",
        totals.plays, totals.tracks, totals.artists
    );
    println!(
        "{} sets, about {} hours playing",
        totals.sets,
        rough_hours(totals.playing_ms)
    );
}

fn summary(
    library: &Library,
    history: &History,
    args: &QueryArgs,
    out: &Output,
) -> Result<(), CoreError> {
    let report = history.report(library, &args.query())?;
    let payload = json!({
        "query": report.query,
        "record": report.record,
        "totals": report.totals,
        "freshness": report.freshness,
        "concentration": report.concentration,
        "quality": report.quality,
        "not_lately": report.not_lately,
    });
    out.emit(&payload, || {
        if report.record.entries == 0 {
            println!("No play history yet. Bring it in with: overtone-cli history import");
            return;
        }
        print_totals(&report.totals);
        if let (Some(first), Some(last)) = (&report.totals.first_date, &report.totals.last_date) {
            println!("From {first} to {last}");
        }
        println!(
            "Found in your library: {} of plays",
            share(report.totals.matched_plays, report.totals.plays)
        );
        for row in report
            .record
            .matching
            .iter()
            .filter(|row| row.entries > 0 && !row.method.matched())
        {
            println!(
                "  {}: {} loads, {} plays",
                row.method.as_str(),
                row.entries,
                row.plays
            );
        }
        let fresh = &report.freshness;
        if fresh.sets >= minimum::FRESH_SETS {
            println!(
                "Tracks not in your history before the set: {}",
                share(fresh.new_tracks, fresh.tracks)
            );
        }
        if let Some(c) = &report.concentration {
            println!(
                "Your top 10% of tracks get {} of plays ({} if you picked at random)",
                percent(c.top_tenth),
                percent(c.top_tenth_by_chance)
            );
        }
        if report.quality.flagged_tracks > 0 {
            println!(
                "Played tracks with a quality flag to review: {}",
                report.quality.flagged_tracks
            );
        }
        if !report.not_lately.is_empty() {
            println!("Not played lately:");
            for row in report.not_lately.iter().take(10) {
                println!(
                    "  {} ({} sets, last {})",
                    name(&row.song),
                    row.sets,
                    row.last_date
                );
            }
        }
    });
    Ok(())
}

fn transitions(
    library: &Library,
    history: &History,
    args: &ListArgs,
    out: &Output,
) -> Result<(), CoreError> {
    let mut found = history.report(library, &args.query.query())?.transitions;
    found.pairs = args.cut(found.pairs);
    out.emit(&found, || {
        let mut table = table(&["From", "To", "Sets", "Sets with both"]);
        for pair in &found.pairs {
            table.add_row([
                name(&pair.from),
                name(&pair.to),
                pair.sets.to_string(),
                pair.sets_with_both.to_string(),
            ]);
        }
        println!("{table}");
        println!(
            "A random order of your sets would give about {:.0} such pairs.",
            found.pairs_by_chance
        );
        for (what, near, all, chance) in [
            (
                "To a near key",
                found.keys.near(),
                found.keys.changes,
                found.keys.near_by_chance,
            ),
            (
                "Within 6% BPM",
                found.bpm.within_six,
                found.bpm.changes,
                found.bpm.within_six_by_chance,
            ),
        ] {
            match chance {
                Some(chance) if all >= minimum::CHANGES => println!(
                    "{what}: {}, against {} in a random order",
                    share(near, all),
                    percent(chance)
                ),
                _ => println!("{what}: {near} of {all}, too few to say more"),
            }
        }
    });
    Ok(())
}

fn show(history: &History, args: &ShowArgs, out: &Output) -> Result<(), CoreError> {
    let query = HistoryQuery {
        rules: args.rules.rules(),
        ..HistoryQuery::default()
    };
    let found = history
        .set(&query, args.set)?
        .ok_or_else(|| no_set(args.set))?;
    out.emit(&found, || {
        println!("{}", set_table(std::slice::from_ref(&found.set)));
        let mut table = table(&["", "Time", "Track", "BPM", "Key", "Deck", ""]);
        for (at, play) in found.plays.iter().enumerate() {
            table.add_row([
                (at + 1).to_string(),
                play.time.clone(),
                name(&play.song),
                or_blank(play.bpm),
                or_blank(play.musical_key.as_ref()),
                or_blank(Some(play.deck).filter(|deck| *deck > 0)),
                if play.new { "new" } else { "" }.to_owned(),
            ]);
        }
        println!("{table}");
    });
    Ok(())
}

fn compare(history: &History, args: &CompareArgs, out: &Output) -> Result<(), CoreError> {
    let side = |text: &str| -> Result<HistoryQuery, CoreError> {
        let query = HistoryQuery {
            rules: args.rules.rules(),
            ..HistoryQuery::default()
        };
        if let Some((from, to)) = text.split_once("..") {
            let date = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
            return Ok(HistoryQuery {
                from: date(from),
                to: date(to),
                ..query
            });
        }
        let set = text.parse().map_err(|_| {
            CoreError::PlayHistory(format!(
                "\"{text}\" isn't a set's number or a period like 2024-01-01..2024-12-31"
            ))
        })?;
        history.set(&query, set)?.ok_or_else(|| no_set(set))?;
        Ok(HistoryQuery {
            set: Some(set),
            ..query
        })
    };
    let found = history.compare(&side(&args.a)?, &side(&args.b)?)?;
    out.emit(&found, || {
        for (title, side) in [(&args.a, &found.a), (&args.b, &found.b)] {
            println!("{title}");
            print_totals(&side.totals);
            println!(
                "Near-key changes: {} of {}",
                side.key_changes_near, side.key_changes
            );
        }
        println!("Tracks in both: {}", found.shared_tracks);
        for row in &found.shared {
            println!(
                "  {} ({} and {} plays)",
                name(&row.song),
                row.plays_a,
                row.plays_b
            );
        }
    });
    Ok(())
}
