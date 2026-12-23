# Play queue and what plays next

Decided December 22, 2026. Implemented in `app/src/store/queue.ts` (the state), `app/src/store/player.ts` (`skip`, `advance`, `playTrack`), and `app/src/components/QueuePanel.tsx`.

## Why

Overtone had no notion of the list it was playing. When a track ended, it looked up that track in whichever table was on screen and played the row after it. If the table had changed to one without the track, playback jumped to the first row of the new table. A queue makes that constant, because a queued track often isn't in the table on screen.

## Decision

- **Two layers.** The queue plays first, then the source: a snapshot of the table's visible IDs at the moment you play from it, with the track of it that played last. A queued track, a checked file or a DJ set doesn't move the source, so the list goes on where it left off and previous returns to it. The snapshot is the memoized array the table already holds, so it costs no copy until you edit it.
- **Everything still to come can be moved or removed,** in the queue, in the source, and from one to the other. Editing the source changes the snapshot only, never the table, a vibe, or a file, and playing from a table again replaces it. Because a queued track can be moved into a source that already holds it, the source keeps its position as an index, not as a track ID.
- **The source stays until you play from another list.** Browsing, searching, and sorting don't change it. The cost: after filtering a table, `J` goes on with the old list until you play something from the new one.
- **A track played from outside a table** (Duplicates, a Quick Double candidate, a file dropped on the Visualizer) goes on through All Tracks in the library's sort order.
- **The queue is for listening, not for preparing a set.** Tracks leave it as they start. It isn't saved as a vibe or synced between devices.
- **If only queued tracks have played, playback stops with the queue,** because there is no list to go on with.
- **Missing files keep their place** and are passed over, so unplugging a drive doesn't empty the queue. Tracks that leave the library leave the queue.
- **The state is in the webview,** beside the transport that already decides what plays next for the player bar, media keys, and Android's background playback. Moving the order to Rust would be worth it for gapless playback, which needs the next track before the current one ends. The queue is stored in `localStorage` as track IDs, which are never reused.

## Reordering

The panel handles pointer events itself instead of using a drag library. Tauri's native drag handler takes HTML5 drags on macOS, so the pointer is the only input that works on every platform. The rows have one fixed height and are already virtualized with `@tanstack/react-virtual`, since selecting all and pressing `Q` can queue the whole library, so the target position is simple arithmetic. The candidates, checked on npm on December 22, 2026:

| Package | Version | License | Last change | Why not |
| --- | --- | --- | --- | --- |
| `@dnd-kit/core` with `@dnd-kit/sortable` | 6.3.1, 10.0.0 | MIT | December 2024 | Works from pointer events, but had no release in two years. |
| `@dnd-kit/react` | 0.5.4 | MIT | December 2026 | Maintained, but still before 1.0. |

Neither was run. Dragging between the queue and the source needed only more of the same arithmetic. Revisit this if lists elsewhere in the app need to be reordered.
