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
      { keys: ["/", "⌘ F"], action: "Search the table" },
      { keys: ["Shift F10"], action: "Open the menu for the focused track" },
    ],
  },
  {
    title: "Tagging",
    shortcuts: [
      {
        keys: ["T", "⌘ K"],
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
      { keys: ["+", "-"], action: "Zoom in or out on the spectrogram" },
      { keys: ["0"], action: "Reset spectrogram zoom" },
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
    title: "Views",
    shortcuts: [
      { keys: ["⌘ 1"], action: "All Tracks" },
      { keys: ["⌘ 2"], action: "Needs review" },
      { keys: ["⌘ 3"], action: "Sync" },
      { keys: ["⌘ 4"], action: "Settings" },
      { keys: ["⌘ 5"], action: "Quick Double" },
      { keys: ["⌘ 6"], action: "Sets" },
      { keys: ["⌘ 7"], action: "Check" },
      { keys: ["⌘ 8"], action: "Duplicates" },
      { keys: ["⌘ 9"], action: "Visualizer" },
      { keys: ["?"], action: "Show this list" },
    ],
  },
];
