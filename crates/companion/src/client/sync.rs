//! SQLite sync orchestration: pushing queued outbox edits and pulling catalog deltas.

use std::collections::HashMap;

use overtone_library::{CompanionHost, CompanionOutboxEntry, Library, SteadyTime, on_todays_clock};
use overtone_model::{HostId, OpId, now_millis};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::http::CompanionClient;
use crate::CompanionError;
use crate::catalog::{SyncImportStats, import_catalog};
use crate::protocol::{CompanionOp, CompanionOpEnvelope};

/// How long an edit the host turned down stays in the list (30 days).
const REJECTED_OP_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Ops sent per request, well under the server's 2 MB request limit.
const OPS_PER_REQUEST: usize = 500;

/// Result of a full two-way companion sync cycle (push outbox + pull catalog).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SyncSummary {
    pub host_id: HostId,
    pub ops_pushed: usize,
    pub ops_skipped: usize,
    pub import: SyncImportStats,
    /// Why the planned sets could not be fetched, if they couldn't. The phone
    /// keeps the ones it has, and the rest of the sync stands.
    pub set_sheets_error: Option<String>,
}

/// The catalog epoch that `host.last_rev` belongs to. The host is told both, so
/// it can tell that its own database went back. `None` without a revision:
/// revision 0 means "I have nothing", which proves nothing.
fn last_epoch(lib: &Library, host: &CompanionHost) -> Result<Option<String>, CompanionError> {
    if host.last_rev == 0 {
        return Ok(None);
    }
    Ok(lib
        .companion_client()
        .companion_host_epoch(&host.host_id)?
        .filter(|epoch| !epoch.is_empty()))
}

/// Sends the edits queued for `host` and clears the ones it answered. Returns
/// how many were applied and how many it turned down (kept for 30 days).
pub fn push_outbox(
    lib: &Library,
    host: &CompanionHost,
    client: &CompanionClient,
) -> Result<(usize, usize), CompanionError> {
    let outbox = lib
        .companion_client()
        .list_companion_outbox(&host.host_id)?;
    let mut ops_pushed = 0usize;
    let mut ops_skipped = 0usize;

    let queued: HashMap<OpId, CompanionOutboxEntry> = outbox
        .iter()
        .map(|entry| (entry.op_id.clone(), entry.clone()))
        .collect();
    // The host places an edit by its age, so the age must not depend on whether
    // this device's clock was set meanwhile.
    let (wall_now, steady_now) = (now_millis(), SteadyTime::now());
    let envelopes = outbox
        .into_iter()
        .map(|entry| {
            Ok(CompanionOpEnvelope {
                op: serde_json::from_str::<CompanionOp>(&entry.payload)?,
                op_id: entry.op_id,
                created_at: on_todays_clock(
                    entry.created_at,
                    entry.queued_at.as_ref(),
                    wall_now,
                    steady_now.as_ref(),
                ),
            })
        })
        .collect::<Result<Vec<_>, CompanionError>>()?;
    let known_epoch = last_epoch(lib, host)?;
    let seen = known_epoch.as_deref().map(|epoch| (epoch, host.last_rev));
    for batch in envelopes.chunks(OPS_PER_REQUEST) {
        let resp = client.push_ops(batch, seen)?;
        ops_pushed += resp.applied.len();
        ops_skipped += resp.skipped.len();

        // An edit the host turns down is dropped from the queue, but kept for
        // 30 days with the reason, so a lost edit leaves a trace. The same
        // step stores that this phone must take the full catalog next: it
        // shows a value the host refused, and the host's revision may not move
        // to say so. In memory alone that would not survive a failed fetch or
        // import after this point, and the next sync would hear "unchanged".
        lib.transaction(|lib| {
            let client = lib.companion_client();
            for skipped in &resp.skipped {
                if let Some(entry) = queued.get(&skipped.op_id) {
                    client.record_rejected_companion_op(&host.host_id, entry, &skipped.reason)?;
                }
            }
            if !resp.skipped.is_empty() {
                client.forget_companion_host_rev(&host.host_id)?;
            }
            let mut settled = resp.applied.clone();
            settled.extend(resp.skipped.iter().map(|s| s.op_id.clone()));
            client.delete_companion_outbox_ops(&settled)?;
            Ok::<_, CompanionError>(())
        })?;
    }
    lib.companion_client()
        .prune_rejected_companion_ops(now_millis().saturating_sub(REJECTED_OP_RETENTION_MS))?;
    Ok((ops_pushed, ops_skipped))
}

/// Runs a full two-way sync cycle with `host`:
/// 1. Pushes queued mobile outbox mutations to desktop and clears acknowledged ops.
/// 2. Pulls the desktop catalog delta (if revision changed) and imports it into `lib`.
/// 3. Takes the desktop's planned sets as they are now.
pub fn sync_with_host(
    lib: &mut Library,
    host: &CompanionHost,
) -> Result<SyncSummary, CompanionError> {
    let client = CompanionClient::new(&host.base_url, &host.token);

    let known_epoch = last_epoch(lib, host)?;
    let (ops_pushed, ops_skipped) = push_outbox(lib, host, &client)?;

    // The desktop turned an edit down, so this phone shows a value the desktop
    // doesn't have. Ask for everything, even if the revision hasn't moved.
    let since_rev = if ops_skipped > 0 { 0 } else { host.last_rev };
    let mut catalog =
        client.fetch_catalog(since_rev, known_epoch.as_deref().filter(|_| since_rev > 0))?;
    // Revision numbers only compare within one epoch. If the host's database
    // was restored or replaced, an equal or lower number means nothing, so
    // take everything. A host that knows this device's epoch has answered with
    // everything already, unless it is one from before that.
    if since_rev > 0
        && catalog.unchanged
        && known_epoch.is_some_and(|known| {
            !catalog.catalog_epoch.is_empty() && known != catalog.catalog_epoch
        })
    {
        catalog = client.fetch_catalog(0, None)?;
    }
    let import = import_catalog(lib, &host.host_id, &catalog)?;
    // The catalog is stored by now, so a problem here must not make the whole
    // sync look failed.
    let set_sheets_error = match client.fetch_set_sheets() {
        Ok(Some(sheets)) => {
            lib.companion_client()
                .save_companion_set_sheets(&host.host_id, &sheets)?;
            None
        }
        // A host from before planned sets were sent.
        Ok(None) => None,
        Err(error) => Some(error.to_string()),
    };

    Ok(SyncSummary {
        host_id: host.host_id.clone(),
        ops_pushed,
        ops_skipped,
        import,
        set_sheets_error,
    })
}
