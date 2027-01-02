# Listen to DJ sets

Open **Sets**, expand **Sets folders**, and choose **Add folder**. On Android, choose the same folder you use for Seal downloads. Overtone reads the recordings where they are and checks for changes at startup and while the app is in the foreground. Use **Refresh** to check immediately after a download finishes. Removing a Sets folder leaves its files on disk.

Choose a folder before scanning it into **All Tracks**. You can put a Sets folder inside a broader library folder, and library scans skip that subtree. Overtone keeps recordings out of the DJ Library, vibes, and sync. If the DJ Library already has tracks in that folder, choose a dedicated Sets folder. Tracks the DJ Library marks as missing don't count.

## Play and find a moment

Open a set and choose **Play set**, or double-click it in the list. The app prepares waveforms in the background and caches them for future listening. Use the waveform to seek, the 15-second back and 30-second forward buttons to adjust, or **Zoom around playhead** for a one-minute view. Use **Add bookmark** to mark a transition, then name it when you like. **Continue listening** brings back your last unfinished set, and each recording remembers its own position on that device.

Embedded Opus, MP3, and M4A chapters appear on the waveform and under **Tracklist**. Choose a chapter to jump to it. Use the search button next to a chapter to look up its title on SoundCloud, Spotify, or Apple Music. Spotify and Apple Music try the installed app first. If Music opens to an empty Search screen, choose **Apple Music on web** to search for the chapter title. Search for a set or chapter title from the Sets list to find the right recording and timestamp. If the audio has no embedded chapters, Overtone can read a same-named `.cue` file that references the recording. You can also choose **Paste tracklist** and enter lines like `12:40 Artist – Title`. Bookmarks and pasted tracklists stay on that device.

## Identify a song

Choose **Identify song** when you hear something you want to know the name of. Overtone listens to up to four 12-second clips from the last half minute, and names a song only when two of them agree. This takes about 5 to 15 seconds. Songs it finds are listed under **Identified songs** with the time, how much faster or slower the DJ plays them, and links to look them up. They stay on that device until you remove them.

Identification is off until you turn it on, either the first time you choose **Identify song** or under **Settings > Song identification**. It uses Shazam and needs an internet connection. Overtone sends an audio fingerprint, which is a list of the loudest frequencies, and never the audio, file names, or your location. Shazam doesn't officially offer this to other apps, so it can stop working at any time.

Results aren't always right, so check each one by ear:

- Remixes, bootlegs, and edits often come back as the original or as another version.
- During a blend, you can get either song. Try again once one of them plays alone.
- Unreleased songs can't be identified until they come out, so an old "ID" can be worth trying again.

Overtone spaces its requests and limits them to 60 an hour and 200 a day. One lookup uses two to four. If Shazam asks Overtone to slow down, lookups pause, and the message says when to try again.

From the terminal, turn it on with `overtone-cli identify on`, then name the song at a moment of any recording:

```bash
overtone-cli identify song "Festival set.opus" 42:10
```

## Inspect the recording

Scroll below **Bookmarks** for embedded details and audio measurements. The bitrate label estimates the encoding tier for Opus, AAC, or MP3. Use the decoded measurements and your ears to assess the recording itself. Add your own **Genre** label and filter by it in the Sets list. These labels stay in Overtone. Overtone decodes the recording to measure stereo separation, low-frequency energy and how often samples reach full scale, and to count any audio packets the decoder skipped. Two-channel files can still be nearly mono. A narrow image or frequent full-scale peaks can help explain what you hear. Use **Recording source** to label a soundboard, room mic, or mixed feed after listening.
