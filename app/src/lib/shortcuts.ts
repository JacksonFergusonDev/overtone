import { shortcutOf } from "../menu/spec";

/** A menu command's shortcut, so help can't show one the menu doesn't have. */
function menuKey(id: string): string {
  const keys = shortcutOf(id);
  if (!keys) throw new Error(`${id} has no shortcut in menu.json`);
  return keys;
}

/** Every keyboard shortcut, for the `?` overlay. Keep docs/desktop-app.md in step. */
export interface ShortcutGroup {
  title: string;
  shortcuts: { keys: string[]; action: string }[];
}

export const SHORTCUT_GROUPS: ShortcutGroup[] = [
  {
    title: "Playback",
    shortcuts: [
      { keys: ["Space"], action: "Play or pause" },
      { keys: ["J"], action: "Next track: from the queue, then the list" },
      { keys: ["K"], action: "Previous track in the list" },
      { keys: ["Q"], action: "Add the selected tracks to the queue" },
      { keys: ["Shift Q"], action: "Play the selected tracks next" },
      { keys: ["←", "→"], action: "Seek back or forward 5 seconds" },
      {
        keys: ["Shift ←", "Shift →"],
        action: "Seek back or forward 30 seconds",
      },
      {
        keys: [menuKey("playback.inspect")],
        action: "Inspect the playing track, or open the playing set",
      },
      { keys: ["1 to 9"], action: "Jump to 10% to 90% of the track" },
      {
        keys: ["⌥ ←", "⌥ →"],
        action: "Previous or next phrase (2 bars, with a track map)",
      },
      {
        keys: ["⌥ Shift ←", "⌥ Shift →"],
        action: "Previous or next section (with a track map)",
      },
    ],
  },
  {
    title: "Track table",
    shortcuts: [
      { keys: ["↑", "↓"], action: "Move the cursor" },
      { keys: ["Shift ↑", "Shift ↓"], action: "Extend the selection" },
      { keys: ["Home", "End"], action: "First or last track" },
      { keys: ["Page Up", "Page Down"], action: "Move by a page" },
      { keys: ["Enter"], action: "Play the focused track" },
      { keys: ["⌘ A"], action: "Select every track shown" },
      { keys: ["Esc"], action: "Clear the selection" },
      { keys: ["/", menuKey("edit.find")], action: "Search the view" },
      { keys: ["Shift F10"], action: "Open the menu for the focused track" },
    ],
  },
  {
    title: "Tagging",
    shortcuts: [
      {
        keys: ["T", menuKey("track.tag")],
        action: "Open the quick-tag palette for the selection",
      },
      {
        keys: ["Enter"],
        action: "Toggle the highlighted vibe (in the palette)",
      },
      { keys: ["⌥ 1 to ⌥ 9"], action: "Toggle a recent vibe (in the palette)" },
    ],
  },
  {
    title: "Quality review",
    shortcuts: [
      { keys: ["I"], action: "Show or hide the quality inspector" },
      { keys: ["Shift I"], action: "Open or close the full track inspector" },
      { keys: ["O"], action: "Mark Verify OK" },
      { keys: ["R"], action: "Mark Replace wanted" },
      { keys: ["U"], action: "Clear the review" },
      {
        keys: ["⌘ Z"],
        action: "Undo a review or a vibe drop, while its message shows",
      },
      { keys: ["L"], action: "Switch the spectrogram between linear and log" },
    ],
  },
  {
    title: "Track inspector",
    shortcuts: [
      {
        keys: [
          "+",
          "-",
          menuKey("spectrogram.zoomIn"),
          menuKey("spectrogram.zoomOut"),
        ],
        action: "Zoom in or out on the spectrogram",
      },
      {
        keys: ["0", menuKey("spectrogram.reset")],
        action: "Reset spectrogram zoom",
      },
      { keys: ["[", "]"], action: "Previous or next track in the list" },
      { keys: ["Esc"], action: "Reset zoom, or return to the previous view" },
    ],
  },
  {
    title: "Quick Double",
    shortcuts: [
      {
        keys: ["D"],
        action: "Audition focused or selected tracks in Quick Double",
      },
      { keys: ["X"], action: "Swap bass owner between Deck A and Deck B" },
      { keys: ["A", "B"], action: "Solo Deck A or Deck B" },
      {
        keys: ["E"],
        action: "Next transition preset",
      },
      { keys: ["T"], action: "Show or hide Tune" },
      { keys: ["V"], action: "Show or hide the deck view" },
      { keys: ["P", "N"], action: "Previous or next move (deck view)" },
      { keys: ["L"], action: "Loop the current move (deck view)" },
      {
        keys: ["W"],
        action: "Hear the current move left out, or put back (deck view)",
      },
      { keys: ["H"], action: "Pause at each move (deck view)" },
      { keys: ["C"], action: "Show or hide captions (deck view)" },
      { keys: ["M"], action: "Switch between Master Tempo and Repitch" },
      { keys: ["R", "Shift R"], action: "Jump 8 or 16 bars before the drop" },
      { keys: ["0"], action: "Jump straight to the drop downbeat" },
      {
        keys: ["[", "]"],
        action: "Shift Deck B earlier or later by 1 bar (Shift for 4 bars)",
      },
      {
        keys: [",", "."],
        action: "Micro-nudge Deck B by 5 ms (Shift for 1 ms)",
      },
      {
        keys: ["J", "K"],
        action: "Next or previous compatible Deck B candidate",
      },
    ],
  },
  {
    title: "Visualizer",
    shortcuts: [
      { keys: ["F"], action: "Fill the screen, or leave fullscreen" },
      { keys: ["Esc"], action: "Leave fullscreen" },
      { keys: ["[", "]"], action: "Previous or next visualizer" },
      { keys: ["S"], action: "Turn Shuffle on or off" },
    ],
  },
  {
    title: "Library",
    shortcuts: [
      { keys: [menuKey("vibe.new")], action: "New vibe" },
      { keys: [menuKey("file.addFolder")], action: "Add a music folder" },
    ],
  },
  {
    title: "Views",
    shortcuts: [
      { keys: [menuKey("view.library")], action: "All Tracks" },
      { keys: [menuKey("view.review")], action: "Needs review" },
      { keys: [menuKey("view.sync")], action: "Sync" },
      { keys: [menuKey("app.settings"), "⌘ 4"], action: "Settings" },
      { keys: [menuKey("view.double")], action: "Quick Double" },
      { keys: [menuKey("view.sets")], action: "Sets" },
      { keys: [menuKey("view.check")], action: "Check" },
      { keys: [menuKey("view.duplicates")], action: "Duplicates" },
      { keys: [menuKey("view.visualizer")], action: "Visualizer" },
      { keys: ["?"], action: "Show this list" },
    ],
  },
];
