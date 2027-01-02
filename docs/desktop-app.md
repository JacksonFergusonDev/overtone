# Using the desktop app

The Overtone desktop app is where you listen to tracks, check flagged files, tag vibes, and sync crates to your DJ software. You can do almost everything from the keyboard; press `?` at any time to see every shortcut.

## Install

Download the file for your computer from the [latest release](https://github.com/JacksonFergusonDev/overtone/releases/latest):

- **Mac with Apple silicon (M1 or newer):** `Overtone_<version>_apple-silicon.dmg`. On an Intel Mac, use the `intel` one. Both need macOS 11 or later.
- **Linux on Ubuntu, Debian, or a distribution based on them:** the `.deb` for your chip (`x86_64` for most PCs, `arm64` for Arm machines). Install it with `sudo apt install ./Overtone_<version>_linux-x86_64.deb`.
- **Other Linux distributions:** the AppImage for your chip. Make it executable (`chmod +x Overtone_*.AppImage`) and open it.

On Linux you need glibc 2.39 or newer, as in Ubuntu 24.04 or Debian 13. If the window stays blank on an NVIDIA graphics card, start Overtone with `WEBKIT_DISABLE_DMABUF_RENDERER=1`. On Linux the keyboard shortcuts below use Ctrl where they show ⌘, and Alt where they show ⌥.

## Set up your library

1. Open **Settings** in the sidebar.
2. Under **Library folders**, choose **Add folder** and pick the folder that holds your music. Overtone indexes files where they are and never moves them.
3. Choose **Scan**. Turn on **Refresh all tags** if you edited tags in another app and want Overtone to read them again.
4. Under **Quality audit**, choose **Audit pending tracks** to analyze every track that hasn't been checked yet. **Re-audit all** analyzes everything again. You can cancel an audit; tracks already analyzed keep their results.

Scans and audits run in the background. Their progress shows in the status bar at the bottom of the window, and the track table updates when they finish.

## Review library health

Open **Library health** to review technical and organization findings together. Filter them, open the relevant workflow, and dismiss or restore findings in bulk. Refresh after a scan or review to capture a new trend point. See [Review library health](library-health.md).

## Choose where sound plays

Under **Settings > Playback**, pick an output device, such as your controller's headphone output. Only Overtone uses it; other apps keep playing through the system output. If the device is unplugged, Overtone plays through the system default until you reconnect it and press play.

## Choose a theme

Open **Settings > Appearance** and pick **Overtone** (navy panels, the default), **Instrument** (pure black for OLED screens, with fine lines, a faint grid, and monospaced readouts), or **Sleeve** (a light theme: off-white paper, black ink, and serif headings, like a record sleeve). The change applies right away, and Overtone remembers it on this device. Verdict, deck, and section colors mean the same in every theme; Sleeve uses darker shades of them so they read on paper. The visualizer and spectrograms stay dark in every theme.

## Browse and play

Overtone opens to **Vibes**, which shows each vibe with its track count and length, and how many flagged tracks are waiting for review. Click a vibe to open it. Choose **All Tracks** in the sidebar to list every track. Click a column header to sort by it, and click it again to reverse the order. Use the search field (`/` or `⌘ F`) to find tracks by title, artist, album, or comment, and the chips next to it to show only certain verdicts or missing files. Once **Check files** finds decode errors inside the music of any track, a **Damaged** chip appears with their count; choose it to list only those tracks. Likewise, **May not import** lists tracks DJ apps are likely to refuse ([Find files DJ apps may refuse](import-check.md)), and **Padded** appears once analysis finds 24-bit files holding zero-padded 16-bit audio.

Click a vibe in the sidebar to show only its tracks, including tracks in vibes nested below it. Choose **Direct tracks only** to leave the nested ones out. Choose **All Tracks** to show everything again.

Double-click a track or press `Enter` to play it. Tracks whose files are missing (for example on an unplugged drive) are struck through and can't be played; reconnect the drive and scan again.

When a track ends, Overtone goes on with the list you played it from. That list stays the same while you open another vibe, search, or sort, until you play a track from somewhere else.

To choose what comes next yourself, use the queue:

- Select one or more tracks and press `Q` to add them to the end of the queue, or `Shift Q` to play them next. **Add to Queue** and **Play Next** in the right-click menu do the same. On a phone, hold a track to open the menu.
- Queued tracks play first and leave the queue as they start. Then the list goes on where it left off. `J` also takes the next track from the queue, and `K` during a queued track returns to the list.
- Playing a track directly keeps the queue for afterwards.
- While a [DJ set](dj-sets.md) plays, `J` and `K` move between its chapters. The queue and the list wait until you play a track again.
- Open the queue with its button in the player bar, or at the top right of the full-screen player on a phone. Below the queue it shows the rest of the list you are playing. Drag any track by its handle to change when it plays, also from the list into the queue or back, or focus the handle and press `↑` or `↓`. While the queue is empty, move a track to the top of the list to play it next. Choose **×** or press `Delete` to take a track out. Double-click a track to play it now, or tap it on a phone.
- Changes to the list last until you play from a table again. They don't touch your vibes, the table, or your files.

Overtone keeps the queue when you quit. A queued track whose file is missing keeps its place and is passed over until the file is back.

The player bar shows the waveform of the playing track. Click or drag on it to seek. The part you've already heard is tinted.

Once a track has a map, the waveform also shows its arrangement: a colored strip along the top for each section (intro, drop, breakdown, and so on), small ticks every 2 bars, and four lanes underneath that light up while the vocals, drums, bass, and everything else play. Hover anywhere to see the section, bar number, and what's playing there. Press `⌥ ←` or `⌥ →` to jump to the previous or next phrase, and `⌥ Shift ←` or `⌥ Shift →` for the previous or next section. The track's details show the same sections with their lengths in bars, how long the intro and outro run without vocals or drums, and where the drums drop out.

To map your library, choose **Settings > Track maps > Map new tracks**, or run `overtone-cli apple map`. On a Mac with macOS 27, Apple's Music Understanding makes the maps. On other computers, Overtone uses its own models, which it downloads on first use (about 158 MB). Those maps are less accurate: they miss some sections, and often miss vocals.

On a Mac with macOS 27, the beat grid comes from two analyses: Overtone's own beat finder and Music Understanding. Mapping compares them for every track. Where they agree you get the more precise grid and BPM. Where they don't, the library highlights the BPM and the **Check grid** filter lists the track: open it in the Visualizer and listen with the beat pulses on to see whether the grid is right.

To chain tracks that mix well, open **Blocks** and [plan with blocks](blocks.md). For long recordings, open **Sets** and [listen to your DJ sets](dj-sets.md). To see what you've played in Serato, open [**History**](play-history.md).

## Tag vibes

1. Select one or more tracks. Click, shift-click to select a range, or `⌘`-click to add single tracks. With the keyboard, use the arrow keys and hold `Shift` to extend the selection.
2. Press `T` (or `⌘ K`) to open the quick-tag palette.
3. Type part of a vibe's name. A check mark means every selected track has the vibe; a dash means some do.
4. Press `Enter` to toggle the highlighted vibe: Overtone adds it to every selected track, or removes it if they all have it already. The palette stays open so you can tag several vibes in a row.
5. If nothing matches, choose **Create vibe** to make a new one. Use `/` to nest vibes, for example `Dubs/Deep`. Vibe names can't contain `#`, `:`, `\`, or `%%`.
6. Press `Esc` to close the palette.

Your nine most recent vibes are listed first when the search is empty; press `⌥ 1` to `⌥ 9` to toggle one directly. You can also drag selected tracks onto a vibe in the sidebar; choose **Undo** in the message that follows, or press `⌘ Z` while it shows, to take that back.

To rename, move, or delete a vibe, right-click it in the sidebar, or hover over it and click the **⋯** button. **New Vibe Inside…** in the same menu makes a vibe nested below it. You can also drag a vibe onto another one to nest it. Moving a vibe takes the vibes below it along, and every track keeps its tags. Deleting a vibe also deletes the vibes nested below it. Your tracks stay in the library.

## Import an existing collection

If your music is already sorted into folders, Serato crates, or Rekordbox XML playlists, **Import Collection** lets you review them together and turn them into vibes. Your files stay where they are.

1. Choose **Import Collection** at the bottom of the sidebar. Check the suggested paths and counts, then choose **Review folder**, **Review crates**, or **Review XML**. Overtone checks Music and mounted Mac drives for Serato’s `_Serato_/Subcrates`, samples Music folders for audio files, and looks for XML filenames containing “rekordbox” in Music and its immediate subfolders. If a source is missing or incorrect, use the add buttons to choose it yourself. Use the add buttons to review several sources together, then select a source card.
2. For each music folder, look through the preview. In **Tree**, drag the background to pan and use the zoom buttons to see more or less of the collection. Select a folder to open its rule beside the node inside the tree. A dashed outline and a crossed-out name mark skipped levels and branches. Switch to **List** to compare destinations side by side. Use **Hide skipped branches** to simplify either view. If the source folder contains tracks directly, open **Source folder rule** to edit their mapping. Serato crates and Rekordbox playlists also have **Tree** and **List** views. New music sources start with **Mirror the folder tree by default** checked. Uncheck it to index folders without assigning vibes by default. Overtone remembers your setting for each imported source.
3. Change the rule for any folder that shouldn't follow the default:
   - **Create or reuse a vibe** makes a vibe with the folder’s name, or a name you type. Overtone replaces unsupported punctuation with spaces in suggested names. If two folders end up with the same vibe, choose whether to combine them or change a name.
   - **Use an existing vibe** adds the tracks to a vibe you already have.
   - **Skip this level** makes no vibe for the folder but keeps going into the folders below it.
   - **Index only** adds the tracks to your library without a vibe.
   - **Skip branch** leaves the folder and everything below it out of this import. If the folder is inside one of your library folders, a normal scan still adds its tracks.
4. When the same layout repeats, such as `My Favourite` and `Everything Else` under every genre, set one rule for all of them under **Repeated folder layouts**.
5. Accept or ignore the name suggestions, such as a known genre alias or a possible typo. Nothing is renamed unless you choose the suggestion.
6. Open a Serato or Rekordbox source card to review the suggestions. **Vibe match** means the crate or playlist shares most of its tracks and a name, or a known genre alias, with a vibe. That vibe can be one you already have, one a music folder would create, or one that the same group in your other DJ app would create. Tracks below skipped levels count too. Select a node to see the destination and shared track count. Use the vibe matches together or approve them individually. Choose **Create separate vibes** to preserve additional memberships, such as a gig crate that overlaps a genre folder. Review groups containing skipped or unavailable files individually. Choosing a group that contains skipped tracks includes those tracks in the import. Unconfirmed groups stay out. So do crates and playlists that Overtone synced from your vibes, marked **Synced by Overtone**, unless you choose a mapping for one.
7. Wait for the preview to update after edits, review the combined counts and any unavailable files, then choose **Apply import**. Expand **Library stats** at the bottom to see exact track and file size totals plus audio properties sampled from up to 64 tracks. A track can receive multiple vibes when you approve several groups that include it.

Overtone matches local file paths and indexes the audio in place. Serato import reads static crates, and Rekordbox import reads exported XML playlists. Repeat imports remember your mappings and keep existing assignments, even after you rename or move a vibe. If you export from Rekordbox again under a new filename, choose **Continue from** the earlier export to keep the choices you made for it. After changing files or crates while a preview is open, choose **Refresh preview** to read them again.

## Check files without importing them

Open **Check** to run the quality audit on files that aren't in your library, such as a download you're not sure about. Drop files, folders, or `.zip` and `.7z` archives onto the view, or choose them with the buttons. Each file gets a verdict, a cutoff frequency, and a reason, and you can open its spectrogram. Nothing is imported, moved, or changed.

From the terminal:

```bash
overtone-cli check ~/Downloads/new-tracks.zip
```

Add `--flagged-only` to list only the files worth a second look.

## Review flagged tracks

The audit flags tracks whose spectrum suggests a lossy source, such as an MP3 re-encoded as a high-bitrate file. Flags are only suggestions: listen and look at the spectrogram before you replace a file. Overtone never deletes or moves files based on a verdict.

A **Pass** doesn't prove a file is good: an MP3 re-encoded from 192 kbps, or CD audio upsampled to 96 kHz, usually passes. The reverse happens too: an MP3 of a muffled recording, with nothing above about 12 kHz, can be flagged although nothing was re-encoded ([what the detector catches and misses](../engineering/spikes/lossless-detector-benchmark.md)).

1. Open **Needs review** in the sidebar. It lists flagged tracks you haven't reviewed yet, worst first, and opens the quality inspector.
2. The inspector shows the verdict, the reason, the estimated cutoff frequency, and a spectrogram with a dashed line at the cutoff. Press `L` to switch the spectrogram between a linear and a logarithmic frequency scale.
3. Press `O` for **Verify OK** if the track sounds fine, or `R` for **Replace wanted** if you want to find a better copy. Press `U` to clear your decision, or `⌘ Z` to undo it while its message shows.
4. The next flagged track is selected automatically, and playback follows if you were listening.

In **All Tracks** or a vibe, press `I` to show or hide the sidebar inspector for the focused track. Press `Shift I`, click **Inspect** in the header, click the expand button in the sidebar inspector, or click the inspect button in the player bar to open the full-page **Track inspector**. It stays pinned to the track you opened, pairs a synced expanded timeline (overview minimap, labeled sections, beat and bar grid, labeled instrument lanes, and optional short-term loudness curve with layer toggles) with a larger pan-and-zoom spectrogram in both time and frequency, and puts all analysis and metadata cards below. Use `[` and `]` to step through the list without leaving the page.

## Find copies and extended edits

Open **Duplicates** and choose **Find matches**. Each pair shows its two files with a Play button, duration, format, and path. Use **Matching encoded audio only** for a faster search that skips decoding. Choose **Stop** to end a long search early and keep the matches found so far. From the terminal, run `overtone-cli duplicates`, or add `--exact` for the fast search and `--json` for machine-readable results.

Matching encoded audio comes from the scan’s audio hashes, which ignore tags. For files with different encodes, Overtone checks pairs with matching artist and base title and listens for aligned audio throughout the track. A possible extended edit shares almost all of the shorter track but adds material to the longer one. Play both files to decide whether they serve different purposes in your sets. The search only reads your files, and substantially different tags or complicated edits can hide a match.

## Audition transitions in Quick Double

Select a track in **All Tracks**, a vibe, or **Needs review** and press `D` (or click **Double** in the header) to test how its drop mixes with compatible tracks in your library. If you select two tracks first, Overtone loads the first into Deck A and the second into Deck B. You can also open **Quick Double** from the sidebar or with `⌘ 5`.

Overtone lines up both tracks' drops on a shared bar grid (16 bars of buildup plus 32 or 48 bars after the drop), folds half-time and double-time tempos (such as 87 and 174 BPM), stretches Deck B to Deck A's tempo with **Master Tempo** on by default, locks kick transients within 35 ms to prevent kick flamming, levels both drops toward `-12 LUFS`, and blends them through a 3-band Linkwitz-Riley isolator, resonant DJ combo filter, beat-synced stereo echo, and plate reverb across twelve transition presets, grouped in the controls as **Blend**, **Cut**, and **Effects**. `E` steps through them in that order.

**Blend** transitions mix the two tracks:

- **Breakdown:** 16-bar pre-drop equal-power crossfade with a gradual bass handoff, gentle high-pass sweep on Deck A's tail, and light reverb glue.
- **Ext. Phrase:** 16-bar S-curve blend straddling the drop (`-8` to `+8` bars) with Deck B's low-pass filter opening into Drop 0, bass swapping on the downbeat, and Deck A easing out post-drop.
- **EQ Blend:** EQ and faders only. Deck B waits with its Low knob off and its Mid and High knobs 30 degrees left of noon. Its fader rises over 8 bars, the two decks swap those knob positions on the drop, then Deck A's fader falls over another 8 bars. In **Tune**, set the fader length to 4, 8, or 16 bars, and **EQ swap** to **Instant** or to turn the knobs over 4, 8, or 16 bars. If a long setting would not fit with your anchor, the swap moves and **Tune** says where it now starts.
- **Filter Sweep:** 8-bar exponential high-pass sweep out on Deck A paired with a low-pass sweep in on Deck B into Drop 0.

**Cut** transitions switch on the drop:

- **Switchup:** Deck B teases Mids and Highs over 4 bars before the drop while Deck A builds light high-pass tension and cuts cleanly on Drop 0 as Deck B hits full-range.
- **Double Drop:** Deck B fades Mids and Highs in over 8 bars with Low cut; at the drop one deck owns 100% of the Low band while the other cuts Low and dips Mid by 2.5 dB. Press `X` at any moment to flip bass ownership between Deck A and Deck B.

**Effects** transitions take Deck A out with an effect or a deck move. Deck B stays silent until it lands full-range where the move ends, which is the drop unless you change **Anchor**:

- **Echo Wash:** 4-bar beat-synced dotted 3/4 stereo echo and plate reverb wash on Deck A whose wet tail rings out over Deck B after Deck A cuts on Drop 0.
- **Echo Out:** echo only. Over the last bar Deck A's echo rises while its fader stays up, then the fader cuts and the repeats ring over Deck B. **Tune** sets the window (1 beat to 4 bars) and the echo's division, wet level, and feedback.
- **Reverb Out:** reverb only. Over 4 bars Deck A's Low knob turns off first, then its fader falls while the reverb holds a long tail that Deck B comes in over. **Tune** sets the window (2, 4, or 8 bars) and the reverb's wet level and decay.
- **Backspin:** Deck A's platter is thrown backwards over the last 2 beats, reaching 4x speed in reverse, and friction slows it to a stop. **Tune** sets 1 beat, 2 beats, or 1 bar.
- **Brake:** Deck A slows to a stop over the last bar, its pitch falling with it, like pressing stop on a turntable. **Tune** sets 1 beat, 2 beats, 1 bar, or 2 bars.
- **Loop Roll:** Deck A repeats a beat over the last bar, halving the loop from 1 beat to 1/2, 1/4, and 1/8 of a beat as the drop approaches. **Tune** sets 1, 2, or 4 bars.

Toggle **Vocal Duck** alongside any preset to duck the non-vocal deck's mids automatically when only one track sings, and press `T` (or click **Tune**) to adjust anchor placement, transition duration (`Cut` to `32` bars), curve shape, filter sweep and resonance, echo division/wet/feedback, and reverb wet/decay live (**Tune** shows only what the preset uses: **EQ Blend** offers anchor, duration, curve, and **EQ swap**; **Echo Out** and **Reverb Out** offer anchor, duration, and their one effect; **Backspin**, **Brake**, and **Loop Roll** offer anchor and duration) while the dual waveforms preview the volume curve, bass handoff, filter sweep, and FX tail.

Each deck's anchor menu lists every detected drop alongside any Serato hot cues saved in the file. Below the two drop-locked waveforms, the candidate list ranks playable tracks by tempo closeness, Camelot key compatibility, and vocal overlap; press `J` and `K` (or click any row) to cycle candidate Track Bs while Deck A stays cached in memory, drag any candidate onto Deck A or Deck B (or click its **A** / **B** buttons) to replace either deck, drag 1 or 2 tracks from the track table onto **Quick Double** in the sidebar, or right-click tracks anywhere in the table or candidate list. A library track that is playing carries on when you open Quick Double, and the decks you pick load paused; press `Space` or **Play** to stop the track and start the double. A playing double likewise carries on when you leave, until you play a track. Overtone never writes anything to your audio files or DJ crates from Quick Double.

**Deck** (or `V`) puts a picture of two decks and a mixer in place of the candidate list, with the transport and waveforms still above it. The knobs, faders, and platters sit where the audio engine has them at that moment of the transition, including when you pause, scrub, or change the preset: EQ knobs are flat at noon and off fully left, the filter knob cuts highs to the left and lows to the right, and the crossfader stays centered because the transitions use the channel faders. A control that is moving lights up in its deck's color. A deck in a loop shows the loop length, and a backspin or brake turns its platter the way it sounds. The tempo slider on Deck B shows how far it is stretched. With **Reduce motion** on, the platters hold still unless a move spins them. In a short window the rest of Quick Double folds up to make room: the deck cards keep their titles and waveforms, the presets become a list, and **Tune** holds the other controls, over the deck. The deck view is not in the phone layout.

**Captions** in the deck view say what the transition is doing and why, such as a high-pass filter rising and what that does to the sound, with a line to the control. A caption appears about a bar before its move, marked **Next**, and at most two show at once. **Why** hides the reasons, and `C` hides the captions. To study a transition, step from move to move with **Previous move** and **Next move** (`P` and `N`), which jump to a bar before the move so you hear it arrive. **Loop move** (`L`) repeats the current move with a bar either side until you seek or change what the transition does. **Pause at each** (`H`) stops as each move begins so you can read, and `Space` carries on. **List** shows every move in order as text, including any that didn't fit in the captions, and choosing one jumps there. Marks along the bottom of each waveform show where that deck's controls move. The captions leave out the Mid dip that **Vocal Duck** makes, which depends on the audio.

To hear why a move matters, choose **Without this move** (`W`), or **Without** beside any entry in **List**. The move loops with one move left out: skip the bass swap and you hear both tracks' bass together. Everything else plays as before, the caption says what to listen for, and the knobs and waveforms show what you hear. Press `W` again to put the move back in the same loop and compare. The whole transition comes back by itself when you go to another move, end the loop, seek, change the preset, **Tune**, bass, solo, or tracks, close the deck view, save, or leave Quick Double. Moves that bring the new track in, such as its fader coming up, say **Needed for Deck B** instead, and moves you couldn't hear the difference of, such as turning down bass that a filter has already removed, say **Too quiet to hear here**. Where the difference is small, the caption says **It can be subtle.** With several moves at once, the button leaves out the one that teaches most among those you'd plainly hear; use **List** to pick another.

Choose **Save transition** to keep a setup, or **Add to block…** to save it and chain the two tracks in a [block](blocks.md).

## Check metadata, sound, and files

The inspector (`I`) also shows, below the quality section, everything Overtone knows about the focused track.

- **Sound:** loudness (LUFS), true peak, loudness range, clipping, and silence before the music, measured by the audit. **Check the file** decodes the whole track with ffmpeg and reports decode errors. Errors only in junk at the very start or end are called out separately, because the music itself is fine. Below that, the scan's import check lists anything DJ apps may refuse, and **Repair…** writes a fixed copy when the problem can be fixed without touching the audio.
- **Metadata:** each field shows where its value came from: **file**, **you**, or the lookup service you accepted it from. Choose **Edit** to set your own value, which rescans never replace, and **Revert** to go back to the file's value. **Show all fields** includes empty ones. A dot marks values the audio file doesn't hold yet; **Write to file…** shows the changes and writes them after you confirm, and **Restore the file's original values…** undoes that, after you confirm. See [Write your values into your files](metadata.md#write-your-values-into-your-files).
- **Suggestions:** **Look this track up** searches MusicBrainz, and AcoustID and Discogs once you add keys in Settings. Each result waits here with its source and match strength. Choose **Accept** (or **Replace** when it would change a value you already have) or **Reject**. Rejected values never come back. Lookups never touch Comment, Grouping, or your Genre.
- **Files:** pick a format and choose **Export a copy…** to write a copy into a folder you pick, with your tags and artwork ([Export copies](export.md)). For WAV and AIFF tracks, **Convert to FLAC…** shows what carries over and writes a verified FLAC beside the original ([Convert to FLAC](convert.md)). The original stays the track your DJ software uses; **Discard the copy** deletes the new file.

In **Settings**, **Metadata lookup** holds your AcoustID key, Discogs token, and optional MusicBrainz contact, and **Look up new tracks** looks up every track that hasn't been looked up yet. **Files** has **Check files** to check every track for decode errors, **Convert to FLAC…** for every WAV and AIFF track, and **Write metadata…** to write every track's values you set or accepted into its file. Checks and conversions need ffmpeg. You can cancel any of them; finished tracks keep their results. **Import check** has an option to show the note about MP3 Info frames that may shift cues between Traktor and Rekordbox, which is off by default.

## Sync to your DJ software

Open **Sync** in the sidebar. The top of the view shows whether Serato, Rekordbox, and Traktor are running, and warns when tracks in your vibes may not import; **Show them** lists those tracks.

- **Serato:** choose **Preview** to see which crate files Overtone would create, update, or delete in each `_Serato_` folder, and any tracks skipped because they're on another drive. Quit Serato, then choose **Apply**. Overtone backs up each folder before writing.
- **Rekordbox:** choose **Preview** to see the playlists Overtone would write to `rekordbox.xml`, then **Export**. You can export while Rekordbox is running. In Rekordbox, open Preferences > Advanced > Database and set **rekordbox xml > Imported Library** to the exported file, then import the Overtone playlists from the **rekordbox xml** section of the sidebar. Import again after each export.
- **Rekordbox My Tags:** choose **Preview** to see which My Tags Overtone would create, update, or remove in the `Overtone` category of Rekordbox's database (preview works while Rekordbox is open). Quit Rekordbox, including **rekordboxAgent** in the menu bar, then choose **Apply**. Overtone backs up the database, edits and checks a copy, then replaces it. Tracks Rekordbox hasn't imported are listed and left out.
- **Traktor:** quit Traktor, then choose **Preview** to see the playlists Overtone would write to the `Overtone` folder in Traktor's collection, and any tagged tracks that aren't in Traktor yet (add them in Traktor, then sync again). Choose **Apply** to write them. Nothing else in the collection changes, and the file is backed up first.
- **USB stick:** choose a vibe, tick every player in the booth, and choose the folder on your stick. **Check** lists the tracks that will be converted or left out and why, and any problem with the stick, such as a format the players can't read. Nothing is written until you choose **Export**. See [Export for the players you'll play on](export.md#export-for-the-players-youll-play-on).
- **Comment tags:** optionally mirror vibes as hashtags, such as `#dubs/deep`, into each file's Comment tag for smart crates and CDJ screens. This writes to your audio files. **Preview** shows each Comment before and after. Only Overtone's own hashtags change. **Restore originals** writes back the Comment each file had before Overtone first changed it, and leaves alone a Comment another app has changed since.

The **History** list shows recent syncs and the backup Overtone made before each one.

To go back to how the files were before a sync, quit the DJ app and choose **Restore…** next to that sync. Overtone shows what changes back, and warns about changes you made in the DJ app since then that you would lose. Choose **Restore…** in the preview to go ahead. Overtone backs up the current files first, so you can undo a restore from its own line in the list. Your vibes in Overtone don't change, so the next sync writes them again.

If Overtone or your Mac stops during a sync, Overtone finishes or undoes the sync the next time it starts. Keep the DJ app closed until a sync finishes. If it opens partway, Overtone stops: quit the app without making changes, and Overtone finishes the sync. A message at the top of **Sync** says when it needs something from you:

- **The DJ app is open, or the drive isn't connected:** quit the app or connect the drive, then choose **Try again**.
- **The files have changed since:** Overtone leaves them alone. Choose **Keep current files…** to carry on with them. The files from before the sync stay in the backup folder.
- **The Rekordbox database is damaged:** this can happen if Rekordbox opens at the exact moment Overtone replaces its database. Keeping the current files doesn't repair it. Choose **Restore backup…** to go back to the database from before the sync.

## The menu bar

On a Mac, the menu bar has Overtone's views and most of its actions and settings. An item does the same as its button in the window, so anything that changes your files or a DJ app's library still shows its preview or asks first. Items turn gray when they don't apply, for example while a dialog is open or no track is selected. A dialog about one track names it, because you can select another while its preview loads.

- **Track** acts on the tracks selected in the table, or on the one in the **Track inspector**. Most of its items need exactly one track.
- **Vibe** acts on the vibe chosen in the sidebar.
- **File > Export Play History** opens **History** at its **Export** card and saves what the card would: the table chosen there as CSV, or everything as JSON.
- **Library** starts work on the whole library. **Preview Sync** only previews: check the changes in **Sync**, then choose **Apply** there.
- **Edit > Undo** undoes typing. **Undo Last Tag or Review** undoes a vibe drop or a review, while its message shows.

The Linux and Android apps have no menu bar.

## Keyboard shortcuts

Shortcuts without `⌘` don't fire while you're typing in a text field. On a Mac, the menu bar runs most `⌘` shortcuts, and those also work while you type. If one takes you to another page, an unsaved metadata field, set tracklist, or set genre is still there when you come back. On Linux, use `Ctrl` for `⌘` and `Alt` for `⌥`; there, of these only `Ctrl K` works in a text field. In a browser on a Mac, `⌘ L` and `⌘ O` stay the browser's own.

### Playback

| Keys | Action |
| --- | --- |
| `Space` | Play or pause |
| `J` | Next track: from the queue, then the list |
| `K` | Previous track in the list |
| `Q` | Add the selected tracks to the queue |
| `Shift Q` | Play the selected tracks next |
| `←` / `→` | Seek back or forward 5 seconds |
| `Shift ←` / `Shift →` | Seek back or forward 30 seconds |
| `⌘ L` | Inspect the playing track, or open the playing set |
| `1` to `9` | Jump to 10% to 90% of the track |
| `⌥ ←` / `⌥ →` | Previous or next phrase (2 bars), once the track has a map |
| `⌥ Shift ←` / `⌥ Shift →` | Previous or next section, once the track has a map |

### Track table

These work when the table has focus (open it with `⌘ 1` or `⌘ 2`, click a row, or press `Tab` to reach it).

| Keys | Action |
| --- | --- |
| `↑` / `↓` | Move the cursor |
| `Shift ↑` / `Shift ↓` | Extend the selection |
| `Home` / `End` | First or last track |
| `Page Up` / `Page Down` | Move by a page |
| `Enter` | Play the focused track |
| `⌘ A` | Select every track shown |
| `Esc` | Clear the selection |
| `/` or `⌘ F` | Search the table. Also works in **Quick Double**, and `⌘ F` in **Sets** |
| `Shift F10` | Open the menu for the focused track |

### Tagging

| Keys | Action |
| --- | --- |
| `T` or `⌘ K` | Open the quick-tag palette for the selection |
| `↑` / `↓`, `Enter` | Pick and toggle a vibe in the palette |
| `⌥ 1` to `⌥ 9` | Toggle a recent vibe in the palette |
| `Esc` | Close the palette |

### Quality review

| Keys | Action |
| --- | --- |
| `I` | Show or hide the quality inspector |
| `Shift I` | Open or close the full track inspector |
| `O` | Mark Verify OK |
| `R` | Mark Replace wanted |
| `U` | Clear the review |
| `⌘ Z` | Undo a review or a vibe drop, while its message shows |
| `L` | Switch the spectrogram between linear and log |

### Track inspector

These work while the full-page **Track inspector** is open. You can also scroll or pinch to zoom (`Shift` for frequency only, `⌥` for time only), drag to pan, click to seek, and double-click to reset zoom.

| Keys | Action |
| --- | --- |
| `+` / `-` or `⌘ +` / `⌘ -` | Zoom in or out on the spectrogram |
| `0` or `⌘ 0` | Reset spectrogram zoom |
| `[` / `]` | Previous or next track in the list |
| `Esc` | Reset zoom, or return to the previous view |

### Quick Double

Press `D` from the track table to load the focused or selected tracks into **Quick Double**. The shortcuts below work while **Quick Double** is open.

| Keys | Action |
| --- | --- |
| `D` | Audition focused or selected tracks in Quick Double |
| `Space` | Play or pause the blend |
| `X` | Swap bass owner between Deck A and Deck B |
| `A` / `B` | Solo Deck A or Deck B |
| `E` | Next transition preset |
| `T` | Show or hide **Tune** |
| `V` | Show or hide the deck view |
| `P` / `N` | Previous or next move, in the deck view |
| `L` | Loop the current move, in the deck view |
| `W` | Hear the current move left out, or put back, in the deck view |
| `H` | Pause at each move, in the deck view |
| `C` | Show or hide captions, in the deck view |
| `M` | Switch between **Master Tempo** and **Repitch** |
| `R` / `Shift R` | Jump 8 or 16 bars before the drop |
| `0` | Jump straight to the drop downbeat |
| `[` / `]` | Shift Deck B earlier or later by 1 bar (`Shift` for 4 bars) |
| `,` / `.` | Micro-nudge Deck B by 5 ms (`Shift` for 1 ms) |
| `J` / `K` | Next or previous compatible Deck B candidate |

### Visualizer

**Cover tint** leans the colors toward the playing track's artwork, nudged by its key. It is off until you turn it on.

On a Mac with an HDR display, **HDR** lets glints and bright cores go brighter than white. It is off until you turn it on.

These work while the **Visualizer** is open. You can also double-click the canvas or click the fullscreen button to enter or leave fullscreen.

| Keys | Action |
| --- | --- |
| `F` | Fill the screen, or leave fullscreen |
| `Esc` | Leave fullscreen |
| `[` / `]` | Previous or next visualizer |
| `S` | Turn **Shuffle** on or off |

### Library

| Keys | Action |
| --- | --- |
| `⌘ N` | New vibe |
| `⌘ O` | Add a music folder |

### Views

| Keys | Action |
| --- | --- |
| `⌘ 1` | All Tracks |
| `⌘ 2` | Needs review |
| `⌘ 3` | Sync |
| `⌘ ,` or `⌘ 4` | Settings |
| `⌘ 5` | Quick Double |
| `⌘ 6` | Sets |
| `⌘ 7` | Check |
| `⌘ 8` | Duplicates |
| `⌘ 9` | Visualizer |
| `?` | Show all shortcuts |
