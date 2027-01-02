# Plan with blocks

A block is a short run of tracks, often two to six, that you know mix well in that order. Use blocks as building blocks for a set: play one whole, or start it when the moment fits and freestyle around it. A block can be a run of double drops, a breakdown that rebuilds, or two tracks you always play together.

You plan with blocks in the desktop app and the CLI. The Android app shows your [planned sets](#look-through-a-set-on-your-phone), but can't change them.

## Make a block

1. Open **Blocks** in the sidebar and choose **New block**. Type a name over **Block 1** and press `Enter`.
2. Under the block, choose a track to start with. After the first one, the list ranks the rest of your library by how well each track follows the last one, with the same score as Quick Double. Scroll for more, or type to search.
3. Use the arrows on a track to move it, or select its title and press `⌥ ↑` or `⌥ ↓`. The **×** button takes it out, and **Undo** puts it back.

You can also right-click tracks in any list and choose **Add to Block…**. A track can be in several blocks, and more than once in the same block.

Between two tracks you see how far the second one's tempo has to move to match the first, and whether their keys mix. Below that is room for notes, and a **Practiced** button to turn on once you have the mix down.

## Work out a transition

1. Choose **Edit transition** between two tracks. Quick Double opens with both loaded.
2. Choose where in each track it happens, the kind, the length, and the bass swap, and adjust until it sounds right. See [Audition transitions in Quick Double](desktop-app.md#audition-transitions-in-quick-double).
3. Choose **Save transition**. The block now shows the two places, the kind, and the length, next to any notes you already made.

For a saved transition, **Edit transition** opens it the way you saved it. You can also change its kind and length in the block itself, without opening it. **Update transition** writes your changes over it, even if you moved where the tracks line up, and keeps your notes. **Save as new** keeps the old one and adds a second, and a menu in the block lets you choose which one it uses. A transition you save after opening the editor from a block becomes that block's choice, and **Back to** takes you to the block again. If a later analysis moved a drop, Overtone tells you so you can choose it again.

Overtone asks before it would lose changes you haven't saved to a saved transition, or to one you started from a block: when you load another pair in Quick Double, or open another mix or saved transition. Looking at other views, opening the same pair again, and **Swap A ↔ B** keep your changes without asking. It doesn't ask about a pair you are only trying out, and it doesn't ask when you quit, so save before you do.

Changing the kind in a block brings that kind's own effects. **Undo** in the message that follows brings back the ones you had.

To start from a pair instead, choose **Add to block…** in Quick Double. It saves the transition and adds both tracks to the block you pick. If that block already ends with Deck A's track, it only adds Deck B's.

## Plan a set from blocks

1. In **Blocks**, choose **New set** next to **Planned sets**, and name it.
2. Under **Add a block**, choose blocks in the order you mean to play them. The same block can be in several sets, and more than once in one.
3. Move and remove blocks as you do tracks in a block. Choose a block's name to open it.

Between two blocks you see the mix from the last track of one into the first track of the next, with the same notes, **Practiced** button, and **Edit transition** as inside a block. If you saved several transitions for those two tracks, the set shows the newest.

A change to a block shows in every set that has it.

### Choose what comes next

**Add a block** lists the blocks that best follow the end of your set first, by the same score as Quick Double, from your set's last track into the block's first. Blocks that start with a mix you marked **Practiced** come before the rest. While you look at a block, **Blocks that can follow** gives you the same list for that block, which helps when you freestyle between blocks.

## Plan the energy

1. In a block, choose a level from 1 (calm) to 5 (peak) beside each track. To rate many tracks at once, select them in any list, right-click, and choose **Set Energy…**.
2. Look at the chart above the tracks. It shows each track's intro, buildups, drops, breakdowns, and outro over time. A planned set shows all its blocks in one chart.

You decide how high a track reaches. Its [track map](desktop-app.md) only shapes the line below that, because a map measures each section against that track's own loudest part. Overtone never sets a level for you. A track has one level, which holds in every block.

A [saved transition](#work-out-a-transition) sets where the chart leaves one track and enters the next: at the two drops or cues you lined up. That shows runs of drop into drop the way you play them. Where you have no saved transition, the track counts in full, so the real set is likely shorter than the chart.

Above the chart you see how long the block or set is, and the longest stretch without a breather: an intro, a breakdown, or an outro. That number needs a track map for every track. Tracks with no level are drawn faded at 3, and tracks with no map are drawn as a flat dashed box. Play a track to map it, or choose **Settings > Track maps > Map new tracks**.

## Look through a set on your phone

1. [Pair your phone](android.md#pair-with-your-computer) with the computer you plan on. If you pair with a home server instead, the phone shows the sets in the server's library, not your computer's.
2. On the phone, open **Sets > Planned** and tap **Sync**. Every planned set is copied, so you can open them later without a connection. Sync again after you change a set.
3. Tap a set.

The chart at the top is the same one as on your computer. Tap a block in it to go there. Below it, each track has its start time in the set, its tempo and key, and its own shape, with the parts you skip faded. Between two tracks you see what you saved about the mix: the two places you line up, the transition, whether you marked it **Practiced**, and your notes. Two tracks that are far apart in tempo or clash in key are marked, and nothing is shown when there is nothing to watch for.

Times come from your saved transitions, as in [the chart](#plan-the-energy). They assume every track plays at its own tempo.

## Take blocks to your DJ software

Every sync to Serato, Rekordbox (as XML), and Traktor includes your blocks, in a **Blocks** folder inside **Overtone**, with the tracks in block order. Each planned set is one crate or playlist in a **Planned Sets** folder, with the tracks of its blocks one after the other. If you have a vibe named `Blocks` or `Planned Sets`, that folder is called **Set Blocks** or **My Planned Sets** instead.

- **Order in Serato:** The crate of a new block or set opens in its own order. If you click another column header in Serato, click **#** to get it back. You can also [reorder a block's crate in Serato](#reorder-a-block-in-serato) and take that order into the block.
- **Repeated tracks:** A track that comes back later in a block or set is listed once, at its first place, because Serato keeps a track only once per crate.
- **Missing files:** Tracks whose file is missing are left out.
- **What stays in Overtone:** Saved transitions, notes, **Practiced**, and energy levels aren't exported. Neither are blocks and planned sets when you sync Rekordbox My Tags or export to a USB stick.

### Reorder a block in Serato

1. In Serato, drag the tracks in a block's crate into the order you want.
2. In Overtone, open **Sync** and choose **Preview** under **Serato**. You can leave Serato open for this. The block is listed under **Reordered in Serato** with the new order.
3. Choose **Use Serato's order** to put the block in that order, or **Keep Overtone's order** and then **Apply** to write the block's order over it. To apply, quit Serato first.

Until you choose, **Apply** syncs everything else and leaves that crate as it is. A choice to keep Overtone's order covers the order you were shown: reorder the crate again and you choose again. If you renamed the block and gave another block its old name, that block's crate waits too. If you also changed the block's tracks in Overtone since the last sync, the preview says so.

**Use Serato's order** keeps your notes. A saved transition you chose stays chosen only if the same track still comes next. A track that the crate doesn't list, such as one on another drive or one whose file was already missing when Overtone last wrote the crate, stays after the track it followed. If a block has tracks on two drives, each drive has its own crate: taking one crate's order can change the order in the other, which the next preview shows.

Overtone can't take the order over, and the next sync writes its own order, in these cases. The preview lists that as a new order before anything is written.

- You also added or removed tracks in that crate in Serato. The sync puts the block's tracks back.
- The block has the same track twice.
- The crate is a planned set's, which spans several blocks. Reorder the blocks or their tracks in Overtone.
- Overtone has no record of writing the crate, because an older version wrote it or you restored a Serato backup since, so it can't tell who changed the order. The record starts with the first preview or sync where the crate and the block match.

Overtone doesn't read an order back from Rekordbox or Traktor.

## In the terminal

```sh
overtone-cli block create "Peak chain" <track> <track> <track>
overtone-cli block ls
overtone-cli block set "Peak chain" <track> <track>
overtone-cli block rename "Peak chain" "Peak chain 174"
overtone-cli block delete "Peak chain 174"
```

`block set` replaces the block's tracks with the ones you list, in that order. `overtone-cli plan` has the same commands for planned sets and takes block names, as in `plan create "Friday" "Warm up" "Peak chain"`. Deleting a block keeps its tracks and their transitions, and the next sync removes its crate or playlist.

```sh
overtone-cli energy set 5 <track> <track>
overtone-cli energy ls
overtone-cli energy clear <track>
```

`overtone-cli sync serato --dry-run` lists blocks reordered in Serato. Then take Serato's order into a block, or write Overtone's over it:

```sh
overtone-cli sync serato-use-order "Peak chain"
overtone-cli sync serato --keep-overtone-order "Peak chain"
```

If the block's crate was reordered on two drives, add `--serato-dir` with the `_Serato_` folder whose order you want.
