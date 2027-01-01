# Plan with blocks

A block is a short run of tracks, often two to six, that you know mix well in that order. Use blocks as building blocks for a set: play one whole, or start it when the moment fits and freestyle around it. A block can be a run of double drops, a breakdown that rebuilds, or two tracks you always play together.

Blocks are in the desktop app and the CLI. The Android app doesn't show them.

## Make a block

1. Open **Blocks** in the sidebar and choose **New block**. Type a name over **Block 1** and press `Enter`.
2. Under the block, choose a track to start with. After the first one, the list shows good matches for the last track, by tempo, key, and vocals. Type to search the whole library instead.
3. Use the arrows on a track to move it, or select its title and press `⌥ ↑` or `⌥ ↓`. The **×** button takes it out, and **Undo** puts it back.

You can also right-click tracks in any list and choose **Add to Block…**. A track can be in several blocks, and more than once in the same block.

Between two tracks you see how far the second one's tempo has to move to match the first, and whether their keys mix.

## Work out a transition

1. Choose **Quick Double** between two tracks. It opens with both loaded.
2. Pick the drops or cues, the preset, and the bass, and adjust until it sounds right. See [Audition transitions in Quick Double](desktop-app.md#audition-transitions-in-quick-double).
3. Choose **Save transition**. The block now shows the preset and the two drops, with room for notes. Turn on **Practiced** once you have it down.

From a block, **Quick Double** opens the transition the way you saved it. Saving again for the same two drops updates it and keeps your notes. Saving for other drops adds a second transition, and a menu in the block lets you choose which one it uses. If a later analysis moved a drop, Overtone tells you so you can choose it again.

To start from a pair instead, choose **Add to block…** in Quick Double. It saves the transition and adds both tracks to the block you pick. If that block already ends with Deck A's track, it only adds Deck B's.

## Take blocks to your DJ software

Every sync to Serato, Rekordbox (as XML), and Traktor includes your blocks, in a **Blocks** folder inside **Overtone**, with the tracks in block order. If you have a vibe named `Blocks`, the folder is called **Set Blocks**.

- **Order in Serato:** A new block's crate opens in the block's order. If you click another column header in Serato, click **#** to get it back. Change the order in Overtone: the next sync replaces a new order you made in Serato. The preview shows it first, and Overtone backs up the crate.
- **Repeated tracks:** A track that comes back later in a block is listed once, at its first place, because Serato keeps a track only once per crate.
- **Missing files:** Tracks whose file is missing are left out.
- **What stays in Overtone:** Saved transitions, notes, and **Practiced** aren't exported. Neither are blocks when you sync Rekordbox My Tags or export to a USB stick.

## In the terminal

```sh
overtone-cli block create "Peak chain" <track> <track> <track>
overtone-cli block ls
overtone-cli block set "Peak chain" <track> <track>
overtone-cli block rename "Peak chain" "Peak chain 174"
overtone-cli block delete "Peak chain 174"
```

`block set` replaces the block's tracks with the ones you list, in that order. Deleting a block keeps its tracks and their transitions, and the next sync removes its crate or playlist.
