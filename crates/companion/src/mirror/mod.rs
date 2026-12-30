//! Mirror mode: a Mac keeps real copies of a home server's tracks in a folder
//! of its own, so Serato, Rekordbox, and Traktor can point at stable paths.
//!
//! The rules, which the tests check:
//!
//! - **Nothing is ever deleted, overwritten, or moved.** A file is placed only
//!   under a name that is free, by a no-clobber rename. A track the server
//!   dropped stays on disk and is flagged `gone`. A track whose audio the server
//!   changed is downloaded again as a new file, and the old file stays, flagged
//!   `superseded`.
//! - **Only the exact audio is accepted.** A download is checked against the
//!   server's audio hash before it takes its place.
//! - **Existing files are matched, not duplicated.** A local track with the
//!   same audio hash becomes the link, with no download, also when the server's
//!   audio for a track changed to one this Mac has. If more local tracks share
//!   the hash than the server has tracks for, or the server has no hash,
//!   nothing is linked automatically.
//! - **A track the server moved is the same track.** The server keys tracks by
//!   path, so a move there is a new server track with the same audio and the old
//!   one goes missing. A link whose server track is gone is pointed at the new
//!   one instead of downloading a second copy, so its file and its local track
//!   (which DJ software knows) stay.
//! - **A chosen Vibe follows a rename.** The choice is kept by slug and by the
//!   server's Vibe ID, which a rename does not change.
//! - **A pass ends when going on is pointless:** the token was revoked, the
//!   server stopped answering, or the folder is gone.
//! - **A pass that does not fit on the disk downloads nothing,** and free space
//!   is checked again before each file.
//! - **The folder must be there.** Overtone does not create it, because a folder
//!   that is missing usually means a disk that is not connected.
//!
//! [`plan_mirror`] decides what to do from data alone. [`run_mirror`] does it.

mod fs;
mod plan;
mod run;

pub use fs::{FREE_SPACE_MARGIN_BYTES, FreeSpace, check_mirror_folder, disk_free_space, plan_fits};
pub use plan::{
    MirrorPlan, PlannedDownload, PreparedPass, Unmatched, VibeChoice, fetch_and_plan, plan_mirror,
    prepare_pass, resolve_vibe_choice,
};
pub use run::{
    MirrorProgress, MirrorRunContext, ServerMirrorFailure, ServerMirrorReport, run_mirror,
};
