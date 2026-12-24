# Import Collection

Import a DJ's existing organization into Overtone. Select local folders, Serato crates, and Rekordbox playlists together. Detect recurring folder patterns and likely equivalents across sources, and let the DJ approve which groups become vibes. Use the approved organization as the starting point for managing library membership in Overtone. A DJ should be able to move an imported vibe, use it in Quick Double, and sync it to connected DJ libraries.

This is a proposed implementation contract. [Matching](collection-import-matching.md) defines how the preview finds similarities. [Evaluation](collection-import-evaluation.md) defines how to measure whether those proposals help across different libraries.

## Scope after import

Import establishes the starting catalog. After setup, the DJ organizes tracks in Overtone. A planned sync workflow will keep linked DJ groups up to date from Overtone vibe assignments without another import. The DJ chooses which groups to link. If a linked group also changed in the DJ app, show the difference and let the DJ decide which changes to apply.

Local folders provide audio paths and evidence of existing organization. Import, vibe edits, and linked DJ sync keep the original audio files at their existing paths. Moving or renaming audio files to reorganize the filesystem is out of scope. Revisit it once in-place organization and linked DJ sync are complete.

## Vibe behavior

- A vibe has a stable `VibeId`, a display name, and a place in one tree. A vibe at any depth can have direct track assignments and child vibes. A track can be assigned to several vibes. Branch queries return the union of direct assignments across the branch and count each track once. Keep direct assignment and branch inclusion available as separate queries. Deriving a branch's membership adds no assignments.
- Preserve existing IDs, assignments, and path/slug behavior. The current path model and transactional subtree rename already support moving an entire branch. Use them as the starting point. A schema change for storage or ordering needs its own evidence. Treat paths as display and export projections when saving new references that must follow a move.
- Show branch counts in the tree and include sub-vibes when browsing a parent by default. Offer **Direct tracks only** and make the active scope visible. Show both counts when needed to explain a difference. Use segment ancestry and track-ID deduplication, including for overlapping assignments.
- Offer drag-and-drop reparenting and a searchable **Move to…** action available by keyboard. Choose an existing parent or the top level. Reject self, descendant, missing destination, and sibling-name collisions. The move keeps the subtree and its IDs together. Resolve the displayed path from IDs after the move. Preserve selection and expansion for moved nodes. A collision offers rename or another destination.
- Keep physical folders, explicit membership, and saved filters distinct. An orthogonal label can be represented in the first release by an explicit assignment to an existing vibe elsewhere in the tree, such as `Selection/My Favourite`. A new facet system and persisted rule-driven crates can use the same scope semantics later.

Overtone already uses [vibe paths and slugs](../../crates/model/src/vibe.rs), [subtree moves](../../crates/library/src/vibes.rs), and [host-side vibe IDs](../decisions/home-server-conflicts.md). Changes to direct membership continue through the existing sync conflict rules. Exports continue to use their target-specific name and membership rules. The import preview previews the Overtone result. Export and linked sync previews should show target limitations. [Vibe tags and DJ export mappings](../decisions/vibe-tags.md)

## Folder import preview

1. Choose an accessible folder, including one already indexed. Walk it in place using the library scanner's eligibility, traversal and path identity rules. Show unsupported or unreadable entries and unscanned branches. Use indexed metadata where available. Preview can inspect tags for selected evidence without indexing, decoding audio, or writing to the catalog. Counts must identify any incomplete branches. Cancel closes the preview without applying it.
2. Show the source tree and proposed vibe tree together. Surface recurring patterns with concrete examples, affected branches and track counts. When multiple roles could fit, show the choice or leave the branch unresolved. An exact mirror is always available as an explicit option. The root is the source selection and can optionally become a vibe.
3. Choose a policy for each branch or apply a rule to multiple matching branches. Show rule exceptions, direct and descendant counts, tracks indexed only or skipped, existing vibes to be reused, and proposed new assignments. Expanding a proposal should reveal the actual affected folders. Keep the same preview available after editing a rule. A folder label used as part of an album or disc is still available as a source label.
4. Review the diff and apply once. Show completion counts and actionable errors. On repeat import, start from the saved rules and exceptions. A summary should highlight new tracks, new branches, unresolved destinations, and changes from the previous preview.

| Folder action | What happens |
| --- | --- |
| Create a vibe or use an existing vibe | Assign direct tracks there and evaluate child folders beneath that destination. The existing destination is identified by ID. |
| Skip this level | Evaluate children under the nearest mapped parent or at the top level. For tracks directly in the skipped folder, preview the choice to assign to the parent or index only. At the top level they default to index only. |
| Index only | Include eligible tracks in the branch in the catalog. Create no vibe assignments for that branch. |
| Skip branch | Omit the branch from this operation. Tracks already cataloged stay available and other library roots retain their scan scope. |
| Add a second assignment | Assign included tracks to another chosen vibe, such as a selection tier, in addition to their primary destination. Show the combined result without double-counting tracks. |

A branch rule applies recursively until overridden. An explicit exception wins over a batch rule for the relevant subtree. Conflicting batch rules require resolution in the preview. A repeated pattern can be restricted to a specific depth and a set of source branches. A rule learned from a confirmed import can propose actions on future matching branches in the next preview.

### Example with a selection tier

Given `DnB/My Favourite/Rollers` and `DnB/Everything Else/Rollers`, plus the same tier pair under several other genres, show a single proposal for those branches. Offer these outcomes:

- **Keep both branches.** Import `DnB/My Favourite/Rollers` and `DnB/Everything Else/Rollers` as distinct vibes.
- **Build a favourites-only tree.** Skip the `My Favourite` level to make `DnB/Rollers`. Mark `Everything Else` as **Index only** if it should stay browsable, or **Skip branch** to omit it from the operation. Tracks directly in `My Favourite` can be assigned to `DnB` or indexed only.
- **Flatten the tiers and keep them filterable.** Map the two branches beneath `DnB` and add an explicit `Selection/My Favourite` or `Selection/Everything Else` assignment. If both branches converge on `DnB/Rollers`, show both source branches and ask whether to combine them. Filter by `DnB` including descendants and `Selection/My Favourite` to recover the DJ selection, or export the selection vibe on its own.

A genre with only one tier gets a separate proposal. A folder of album rips can be indexed without making the disc or album titles into vibes. The initial release should support selecting multiple source branches for a shared rule, previewing direct tracks, and handling these exceptions.

## Import from multiple sources

1. Add one or more local folders, Serato `Subcrates` directories, or Rekordbox XML exports to one preview. Read explicit memberships from Serato's static crates and Rekordbox's exported playlists. Preserve literal group paths, including nesting. Show missing, unsupported, and unreadable references and identify the groups they affect. Import works in place and reads the selected sources without modifying them.
2. Match file references by the scanner's canonical path and existing catalog identity. Separate copies remain separate tracks. Compare each crate or playlist with the vibes the import can reach, whether they are already in the catalog, come from a folder, or come from another DJ source. [Matching](collection-import-matching.md#match-crates-and-playlists-to-vibes) defines the evidence. Show the overlap counts and leave weak or ambiguous candidates unchecked. Leave out the crates and playlists Overtone synced itself. A proposed match is a choice about groups the DJ already curated.
3. Let the DJ accept suggestions in bulk, choose another folder mapping or existing vibe, create a new vibe, index the group's tracks only, or leave the group out. A crate with no confirmed mapping stays out until the DJ chooses an action. An explicitly ignored group stays out of later suggestions and bulk approval. Preserve multiple direct vibe assignments when a track belongs to several approved groups. If a folder and a playlist map to one vibe, take their union, including eligible tracks unique to each source.
4. Show one diff with unique tracks and unique track–vibe pairs across the selected sources. Apply the approved diff once, with source-specific rules and provenance. Repeat imports follow the saved vibe IDs after renames and moves. A deleted destination requires a new decision. Membership that disappears from a source remains assigned in Overtone and is surfaced for review.

For example, `Late Night` on disk and `After Hours` in Serato may share most tracks. Confirm that they feed the same vibe, then create a separate `Warm Up` vibe from another crate. Tracks in both groups receive both approved vibes. A gig crate can stay out even if it overlaps heavily with either group.

### Apply and re-import

- Use shared Rust types and logic in core and library. Keep source snapshots and mapping inputs independent of the desktop controls. DJ adapters supply explicit membership and source keys. Vibe import delivers track sets. Live Rekordbox database import, playlist order editing, and smart-rule translation are subsequent work.
- Keep source identity as the selected canonical root plus literal relative path segments. Source comparison keys are for detection only. Use the existing indexed path and track ID to reconcile files, including overlapping roots. Keep separate files as separate catalog tracks even when duplicate review could match their audio. Surface unsupported filenames, permission failures, and disconnected roots using scanner conventions.
- Read each source once per review and plan every edit from that snapshot, because reading takes most of a preview's time. **Refresh preview**, a changed source and a finished import read again. Applying always compares the approved plan with a fresh read.
- Store approved mapping rules and exceptions per import source. A mapped crate or playlist is stored as its destination vibe ID only. A reference to a folder or a new vibe's name lasts as long as the preview. Map resolved groups to destination vibe IDs and record the source decision that created each import contribution. If a destination ID was deleted, ask for a destination again. A rename or move follows the stored ID. A source rename is a new source path until the DJ confirms a remap. A Rekordbox XML export often gets a new filename, so when a new export shares playlists with an imported one, offer to continue from it. Continuing moves the saved rules and import history to the new file.
- Approving that several folders share a vibe is remembered through their saved vibe IDs. Ask again only when a folder that did not already feed the vibe joins it, not when the vibe is renamed.
- Separate the read and planning phase from the database commit. Prepare eligible scan updates before taking a write transaction. Revalidate the approved preview against source changes, tracks, destinations, relevant memberships, and mapping revisions. Show a refreshed diff when inputs changed materially. Use one transaction for the approved catalog updates, vibe creation and assignments, and import records. Reuse existing scanner read/index primitives rather than calling the ordinary multi-commit scan as the apply step. Skip missing-state reconciliation in a collection import. Report per-entry failures before requesting approval of any reduced result.
- Initial apply and repeat import are additive. An unchanged re-import is a no-op. Track which pairs the import added versus pairs already present, and use the existing assignment removal history or an import suppression record to honor a deliberate unassignment on later imports. Multiple source folders can support the same assignment. Removing a source file, moving an assignment, changing a rule, or losing a mount produces a reviewable difference without automatically undoing existing curation. Explicit removals and an ownership-aware undo can be added after the additive flow. Use the project's existing bulk-edit snapshot policy.
- **Skip branch** applies to this import profile. Ordinary scans of already registered roots may index those tracks separately but create no vibe assignments. Explain that in the preview. The first slice can index selected tracks without registering the entire source as a new scan root. Only register a full scan root with a separate explicit choice.
- Keep the workflow local. Import approvals write catalog data only. Deliberate exports and tag mirroring use their existing entry points. Test all filesystem behavior against fixtures and scratch directories.

## Quick Double scope

Filter eligible Deck B tracks before [compatibility ranking](../../app/src/lib/quickDouble.ts) and the visible result limit. Keep the existing musical and text filters composable with these options:

- **All tracks** uses the current pool.
- **Shares a vibe with Deck A** requires at least one shared direct vibe ID. An assignment to a parent and one to a child are separate. A track with several vibes matches if any direct membership overlaps. When Deck A has no vibes, show an empty scope and offer **All tracks**.
- **Within a selected vibe** uses a stable vibe ID with **Include sub-vibes** on by default. Turning it off limits results to direct assignments. Show the selected path, update it after a move, and ask for another vibe if it was deleted. Keep Deck A-relative sharing up to date when Deck A changes.

Choose Deck B without changing Deck A's selection. If a filter excludes the current Deck B, leave the active decks playing and apply the scope to subsequent choices. Keep next/previous navigation within the filtered pool. A selected parent can include sibling sub-vibes, while shared direct membership can restrict the search to a leaf such as `DnB/Rollers`.

## Delivery order

1. Land common direct/branch queries and stable tree moves through the desktop and existing library APIs. Verify overlapping counts, clashes, saved references, and legacy paths. Connect the same scope semantics to Quick Double.
2. Ship the first end-to-end folder workflow with explicit actions, one repeated-tier proposal, editable exceptions, and transactional additive apply and re-import. Exercise preview → apply → move → Double → re-import against fixtures. Verify the dark desktop workflow at the default and minimum sizes, with keyboard and pointer, and record any manual checks in the feature commits.
3. Improve proposals using the alias and fuzzy matcher and the labeled evaluation corpus. Compare against exact mirroring and manual mapping before widening defaults.
4. Add read-only Serato and Rekordbox XML adapters and review cross-source mappings in a single import. Then import two or three real libraries and record the [results](collection-import-evaluation.md#results-so-far) before adding more review controls or changing the defaults.
5. Verify that a vibe membership edit in Overtone can update a linked DJ group without another import. Start with one supported target, preview the changes, and review external edits before applying.

## Reference workflows

- Lexicon distinguishes dropping a folder into the track browser from turning it into playlists. Its import settings remember selected playlists, and its handling of direct tracks in a parent illustrates why each export target needs its own projection. [Playlists](https://www.lexicondj.com/manual/playlists) · [Import options](https://www.lexicondj.com/manual/import-options)
- Rekordbox My Tag filters cut across the playlist tree. Combine branch membership with explicit tier labels using the same filtering approach. [Rekordbox manual](https://cdn.rekordbox.com/files/20250923135156/rekordbox7.2.3_streaming_service_usage_guide_EN.pdf#page=31)
- Picard and Mp3tag extract values from path segments. Borrow editable path examples and preview results. [Picard](https://picard-docs.musicbrainz.org/en/latest/usage/tags_from_file_names.html) · [Mp3tag](https://docs.mp3tag.de/converters/import-tags-from-filenames/)
- Eagle separates folders, tags, and stored filters. Lightroom catalogs in place and separates manual collections from smart collections. digiKam combines hierarchical keyword browsing with overlapping assignments and moves whole keyword subtrees. [Eagle](https://en.eagle.cool/blog/post/folders-or-tags) · [Lightroom import](https://helpx.adobe.com/lightroom-classic/desktop/import-photos/import-photos-video-catalog.html) · [Lightroom collections](https://helpx.adobe.com/lightroom-classic/desktop/organize-photos-in-lightroom-classic/photo-collections.html) · [digiKam](https://docs.digikam.org/en/asset_management/organize_find.html#tagging-and-keywords)
