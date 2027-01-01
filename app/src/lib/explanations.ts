/**
 * Short, plain-language explanations of how Overtone's features work, shown
 * by the (i) buttons beside them. Kept in one place so they can be read and
 * edited together. Each is drawn from the user docs in `docs/` and the
 * decisions in `engineering/decisions/`; change them when the feature changes.
 */

export interface Explanation {
  title: string;
  /** Paragraphs before the list. */
  intro: string[];
  /** Labeled lines, such as what each sound does in a visualizer. */
  list?: { label: string; text: string }[];
  /** Paragraphs after the list. */
  outro?: string[];
}

const VISUALIZER_REACTS =
  "Overtone hears kicks, bass, claps and snares, hats, downbeats, builds, and drops in the playing audio and the track's beat grid, and each one moves its own part of the picture.";

export const EXPLANATIONS = {
  quality: {
    title: "How the quality verdict works",
    intro: [
      "Overtone decodes the audio itself and ignores what the file says it is. Then it checks how high the frequencies reach. Lossy formats such as MP3 throw away the highest ones: a 128 kbps MP3 stops around 16 kHz and a 320 kbps one around 20 kHz, while real CD-quality audio usually reaches 21 to 22 kHz. A FLAC or WAV that stops early was probably made from a lossy file.",
      "For WAV, AIFF, and FLAC, a trained model gives a second opinion. It catches fakes whose top end fades out gently, which the cutoff check can miss.",
    ],
    list: [
      { label: "Pass", text: "Nothing suspicious." },
      {
        label: "Warning",
        text: "Something looks off, but it's often a real master. Worth a listen.",
      },
      { label: "Suspect", text: "Very likely made from a lossy file." },
      {
        label: "Inconclusive",
        text: "Too little treble to judge, common for dub, ambient, and older masters.",
      },
    ],
    outro: [
      "A verdict is a lead, not proof. Vinyl rips, old masters, and dark mixes can look lossy, so listen and look at the spectrogram before you replace a file. Overtone never deletes or moves a file because of a verdict.",
    ],
  },
  keyBpm: {
    title: "Where key and BPM come from",
    intro: [
      "Overtone shows the first key and BPM it finds, in this order: the file's tags, other data in the file (such as Mixed In Key's), then Serato, Traktor, and Rekordbox's libraries. A track with no key anywhere gets one from Overtone's own analysis, which uses the same method as KeyFinder and Mixxx.",
      "When sources disagree, the value is underlined and this list shows what each one says. BPMs within 1 of each other count as the same.",
      "Overtone only reads the DJ apps' libraries, from a copy, so they can stay open. A detected key is never written into your files or DJ apps. It matches Serato exactly on about two thirds of tracks, so check it by ear.",
    ],
  },
  trackMaps: {
    title: "How track maps work",
    intro: [
      "A track map is where the sections start, where the vocals, drums, bass, and other parts play, and the beat grid. It feeds the Intro and Outro columns, the arrangement strip, the stem lanes, Quick Double's drops, and the visualizers.",
      "On macOS 27 or later, Apple's Music Understanding makes the map on your Mac in a few seconds a track. Elsewhere, Overtone uses its own on-device models: Beat This! for beats, Open-Unmix to hear each instrument, and YAMNet to recognize sounds. They download once, about 158 MB.",
      "Overtone then checks the beat grid against its own beat finder and marks tracks whose grid drifts, so you can check them by ear. Mapping only reads your files and never writes to them or to DJ apps.",
    ],
  },
  "analysis.reduced": {
    title: "What reduced analysis misses",
    intro: [
      "Overtone's own models made this track's map, because Apple's Music Understanding needs a Mac on macOS 27 or later. Compared with Music Understanding's map, measured on 50 tracks:",
    ],
    list: [
      {
        label: "Sections",
        text: "Section starts land within 2 seconds of Music Understanding's about 6 times in 10, so some sections are missed or split in two.",
      },
      {
        label: "Drums and bass",
        text: "Followed almost as well.",
      },
      {
        label: "Vocals",
        text: "Often missed, or heard where there are none, so the bars without vocals in the intro and outro are less reliable.",
      },
    ],
    outro: [
      "If you have a Mac on macOS 27 or later, map the track there. A phone paired with that Mac uses the Mac's map after its next sync.",
    ],
  },
  "analysis.basic": {
    title: "What basic analysis misses",
    intro: [
      "Quick Double found this track's drops without a Music Understanding map. It takes the loudest sections from Overtone's own section finder, then adds the track's Serato cues. If neither gives anything, it starts at bar 17 and marks the drop as guessed.",
      "Drops can be missed, or land a phrase early or late. Listen to the drop, and pick another from the deck's drop list if it's wrong.",
    ],
    outro: [
      "For better drops, map the track with Music Understanding on a Mac with macOS 27 or later. A phone paired with that Mac uses the Mac's map after its next sync.",
    ],
  },
  "analysis.minimal": {
    title: "What minimal analysis misses",
    intro: [
      "Beat This!, Overtone's beat finder, couldn't run, usually because its model isn't downloaded yet and the device is offline. A simple estimator found the beats and sections instead.",
      "The beat grid can be off, so the two tracks may drift apart, and drops are found less reliably than with basic analysis. Overtone downloads the model the next time it's online.",
    ],
  },
  loudness: {
    title: "How loudness is measured",
    intro: [
      "The audit measures loudness the way streaming services and broadcasters do (EBU R128), in LUFS. Closer to 0 is louder: modern club masters sit around -5 to -9 LUFS, and older or quieter masters around -12 to -16.",
    ],
    list: [
      { label: "Loudness", text: "The average over the whole track." },
      {
        label: "True peak",
        text: "The highest point, including between samples. Above 0 dB it may distort on some players.",
      },
      {
        label: "Loudness range",
        text: "How much the level changes between quiet and loud parts.",
      },
      {
        label: "Clipping",
        text: "Samples stuck at full scale, which usually sounds harsh.",
      },
    ],
  },
  duplicates: {
    title: "How duplicates are found",
    intro: [
      "First Overtone looks for files with identical encoded audio, ignoring tags, using the audio hashes it takes when it scans. This part is quick.",
      "Then it compares tracks with the same artist and title but different files. It decodes both, lines them up, and checks that the sound matches throughout. A longer version that contains almost all of a shorter one is shown as a possible extended edit.",
      "The search only reads your files. Matches are leads: play both, because an edit and a club mix can serve different purposes. Tracks with very different tags, or edits with several cuts or tempo changes, can be missed.",
    ],
  },
  quickDouble: {
    title: "How Quick Double lines up two tracks",
    intro: [
      "Overtone finds each track's drop on its beat grid and lines the two up bar for bar. It folds half and double time (87 and 174 BPM count as the same), then stretches Deck B to Deck A's tempo. Master Tempo keeps its pitch; Repitch changes pitch with speed, like a turntable.",
      "Next it slides Deck B by a few milliseconds so the kicks land together, levels both drops to the same loudness, and blends them through a three-band EQ, filter, echo, and reverb following the transition preset.",
      "Candidates are ranked by how close the tempo is, whether the keys mix on the Camelot wheel, and whether vocals would clash. Quick Double plays its own audio and never writes to your files or crates.",
    ],
  },
  serato: {
    title: "How Serato sync works",
    intro: [
      "Each vibe becomes a crate inside an Overtone crate. Overtone writes the crate files Serato uses straight into each _Serato_ folder, on your Mac and on drives that hold your tracks.",
      "Preview shows which crates would be created, changed, or removed. Quit Serato before Apply, because Serato rewrites its files when it quits. Overtone backs up each _Serato_ folder first and only touches its own crates.",
    ],
  },
  commentTags: {
    title: "How Comment tags work",
    intro: [
      "Overtone writes each track's vibes as hashtags, such as #dubs/deep, into the Comment tag of the audio file. Smart crates in Serato, Rekordbox, and Traktor can filter on them, and CDJs show them on screen.",
      "This is the one sync that changes your audio files, and only their Comment tag. Only Overtone's own hashtags change, and Restore originals puts back each Comment as it was before Overtone first touched it.",
    ],
  },
  rekordboxXml: {
    title: "How the Rekordbox export works",
    intro: [
      "Overtone writes your vibes as playlists in a rekordbox.xml file, which Rekordbox can import. It never touches Rekordbox's own database, so Rekordbox can stay open.",
      "Point Rekordbox at the file once, in Preferences > Advanced > Database, then drag the Overtone playlists in from the rekordbox xml section of its sidebar. Export and import again after you change vibes.",
    ],
  },
  rekordboxTags: {
    title: "How Rekordbox My Tags sync works",
    intro: [
      "This writes each vibe as a My Tag in an Overtone category, directly in Rekordbox's database (master.db). Your own My Tags and categories stay as they are.",
      "Rekordbox must be fully quit, including rekordboxAgent in the menu bar, because it holds the database open. Overtone backs up the database first, makes the changes on a copy, checks the copy, and only then swaps it in. If anything fails, the original is untouched.",
      "Tracks must already be in Rekordbox. Ones it hasn't imported are listed and skipped.",
    ],
  },
  traktor: {
    title: "How Traktor sync works",
    intro: [
      "Overtone adds your vibes as playlists in an Overtone folder in Traktor's collection file (collection.nml). Everything else in the file, including your playlists, cues, and track info, stays byte for byte the same.",
      "Quit Traktor first: it rewrites the collection when it quits, which would undo the sync. Overtone backs up the file before writing. Tracks Traktor hasn't imported are listed and skipped.",
    ],
  },
  visualizers: {
    title: "How the visualizers work",
    intro: [
      VISUALIZER_REACTS,
      "Builds gather tension and drops release it. Drops are heard in the audio itself rather than taken from section labels, so they land on time. The scene changes look when a section starts, or every 8 or 16 bars.",
      "Shuffle moves between visualizers on the same schedule. Choose one to see how it reacts.",
    ],
  },
  "visualizer.pulsar": {
    title: "How Pulsar works",
    intro: [
      `A spinning neutron star with a disk of matter and a magnetic field. ${VISUALIZER_REACTS}`,
    ],
    list: [
      { label: "Kick", text: "A wave across the disk." },
      {
        label: "Bass",
        text: "The magnetic field swells and vibrates at the note's pitch.",
      },
      { label: "Snare or clap", text: "The crust cracks and sprays plasma." },
      { label: "Hats", text: "Glints in the disk." },
      { label: "Downbeat", text: "A beam swings past you and flares." },
      {
        label: "Build",
        text: "It spins faster and the field tightens as matter falls in.",
      },
      { label: "Drop", text: "A supernova, then a second pair of beams." },
    ],
  },
  "visualizer.blackHole": {
    title: "How Black Hole works",
    intro: [
      `A black hole with a glowing disk of gas and two jets. ${VISUALIZER_REACTS}`,
    ],
    list: [
      { label: "Kick", text: "A shock crosses the disk." },
      {
        label: "Bass",
        text: "The gas thickens, glows, and ripples at the note's pitch.",
      },
      { label: "Snare or clap", text: "Loops of plasma arc off the disk." },
      { label: "Hats", text: "Sparks in the gas." },
      { label: "Downbeat", text: "Knots of light fire up both jets." },
      {
        label: "Build",
        text: "The disk drains inward and the light goes out.",
      },
      {
        label: "Drop",
        text: "It reignites from the inside out and throws off a shell.",
      },
    ],
  },
  "visualizer.particles": {
    title: "How Particles works",
    intro: [
      `A cloud of dust carried by a simulated fluid that the music stirs. ${VISUALIZER_REACTS}`,
    ],
    list: [
      { label: "Kick", text: "A soft pulse spreads from the core." },
      {
        label: "Bass",
        text: "Whirlpools circle the core: wide for low notes, tight for high ones.",
      },
      {
        label: "Snare or clap",
        text: "Hot jets break out and roll up into plumes.",
      },
      { label: "Hats", text: "Glints and a shiver of fine turbulence." },
      { label: "Downbeat", text: "Two smoke rings shoot out." },
      { label: "Build", text: "The cloud spins up into a tight, hot core." },
      {
        label: "Drop",
        text: "It all bursts outward and keeps churning after.",
      },
    ],
  },
  "visualizer.ink": {
    title: "How Ink works",
    intro: [
      `Wet paint carried by a simulated fluid, with the music written into it: the lines on screen are a record of the last half minute of the track. ${VISUALIZER_REACTS}`,
    ],
    list: [
      { label: "Kick", text: "A new band of color starts." },
      {
        label: "Bass",
        text: "Whirlpools and ripples: wide for low notes.",
      },
      {
        label: "Snare or clap",
        text: "A stylus cuts through the paint and pours a bright line.",
      },
      { label: "Hats", text: "Hairlines in the ink." },
      { label: "Downbeat", text: "A gold line and puffs that curl up." },
      { label: "Build", text: "The ink darkens and winds around one spot." },
      { label: "Drop", text: "It splashes out in a new palette." },
    ],
  },
  "visualizer.fractal": {
    title: "How Fractal works",
    intro: [
      `Folding rings inspired by the shader artist Kishimisu. On the bar grid the rings bend from one of eight shapes into the next, each shape in its own color. ${VISUALIZER_REACTS}`,
    ],
    list: [
      { label: "Kick", text: "A ripple runs out through the rings." },
      {
        label: "Bass",
        text: "The pattern swells and its inner rings thicken.",
      },
      { label: "Snare or clap", text: "A flare runs outward along one side." },
      { label: "Hats", text: "Glints on the outer rings." },
      { label: "Downbeat", text: "A ring of light closes in from the edge." },
      {
        label: "Build",
        text: "The rings tighten and slow, and the edges go dark.",
      },
      {
        label: "Drop",
        text: "The rings rush outward behind a shell of light.",
      },
    ],
  },
  "visualizer.kaleidoscope": {
    title: "How Kaleidoscope works",
    intro: [
      `A machine of metal blocks, laid out by folding mirrors, over a furnace. On the bar grid it refolds from one of four shapes into the next. ${VISUALIZER_REACTS}`,
    ],
    list: [
      {
        label: "Kick",
        text: "A figure of blocks is punched up, a different one each time.",
      },
      {
        label: "Bass",
        text: "The furnace burns higher for as long as it lasts, and spreads wider for low notes.",
      },
      {
        label: "Mids",
        text: "Inlaid lines light up, each block on its own notes.",
      },
      { label: "Vocals", text: "A beam of light stands on the heart." },
      {
        label: "Snare or clap",
        text: "Blocks tip like slats and flash the accent color.",
      },
      {
        label: "Hats and highs",
        text: "Sparks jump from the seams, and embers rise.",
      },
      {
        label: "Downbeat",
        text: "The mirrors turn one step, and the pattern refolds.",
      },
      {
        label: "Build and drop",
        text: "The mirrors close in around a rising spire, then spring open as blocks tear loose and hang over the fire.",
      },
    ],
  },
  "visualizer.oscilloscope": {
    title: "How Oscilloscope works",
    intro: [
      "An instrument that shows the sound itself. It draws the playing waveform like a lab oscilloscope, triggered on each cycle so steady notes hold still. The glass keeps a short afterglow, so a repeating note builds up brighter than a passing one.",
      "Below it the same sound is split into four frequency bands, from sub-bass to treble, so you can see which part of the mix is moving. It never draws anything the audio doesn't contain.",
    ],
  },
  "history.counts": {
    title: "What counts as a play",
    intro: [
      "Serato marks a track as played, and notes when you loaded it and when the deck was next loaded. Overtone counts it as a play if that was at least 60 seconds. The same track loaded again within 30 minutes, with no other play in between, is still the same play.",
      "A set is at least 5 plays in one Serato session with no more than 30 minutes between loads.",
    ],
    list: [
      {
        label: "Time playing",
        text: "An estimate, from each play to the next, counting at most 10 minutes for one track. Serato doesn't record what the crowd heard.",
      },
    ],
    outro: [
      "You can change the 60 seconds, 30 minutes, and 5 plays under Data, Rules and export.",
    ],
  },
  "history.lately": {
    title: "What Not played lately means",
    intro: [
      "Tracks in at least 5 of the sets you're looking at that you haven't played for your latest 15 sets, whatever the filters. They're here so you can remember them, not because you should play them.",
    ],
  },
  "history.keys": {
    title: "How key changes are counted",
    intro: [
      "Overtone looks at each track and the next one you loaded in the same set. A near key is the same key, one step round the Camelot wheel, or the relative major or minor.",
      "Some of that happens by luck, so the number beside it says how often the same tracks would land on a near key in a random order. The keys are the tracks' own: Serato doesn't record key shift or the pitch fader.",
    ],
  },
  "history.bpm": {
    title: "How BPM changes are counted",
    intro: [
      "The change from each track's BPM to the next one's in the same set. Half and double time count as the same tempo, so 87 into 174 is no change.",
      "These are the tracks' own BPMs. Serato doesn't record where the pitch fader was.",
    ],
  },
  "history.pairs": {
    title: "What makes a pair",
    intro: [
      "One track loaded straight after another in at least 3 different sets. Sets with both counts every set that had the two of them, in any order.",
      "To show what luck alone would do, Overtone works out how many pairs this strong you'd expect if each set had the same tracks in a random order.",
    ],
  },
  "history.vibes": {
    title: "How vibe plays are counted",
    intro: [
      "A track counts once for a vibe if it has that vibe or one inside it. A track with several vibes counts for each, so the plays add up to more than your total.",
    ],
  },
  "history.concentration": {
    title: "How favorites are measured",
    intro: [
      "The curve starts with the track you played most. The higher it rises above the dashed line, the more you return to favorites. The dashed line is what you'd get by picking every play at random from a crate just big enough that as many tracks get played. It isn't straight, because luck also plays some tracks more than others.",
    ],
    list: [
      {
        label: "Gini",
        text: "0 when every track has the same number of plays, near 1 when one track has nearly all of them.",
      },
      {
        label: "Effective tracks",
        text: "How many tracks, all played equally often, would be as varied as your history.",
      },
    ],
  },
  "history.fresh": {
    title: "What counts as a new track",
    intro: [
      "A track is new in a set if your history doesn't have it before that. You may have played it before the history starts, so the first 10 sets, when everything looks new, are left out.",
      "A new track came back if you played it in another set within 90 days. Tracks first played less than 90 days before your last set are left out, because they haven't had the chance.",
    ],
  },
  "history.overlap": {
    title: "How sets are compared",
    intro: [
      "The tracks two sets share, out of all the tracks in either. Two sets with the same tracks score 100%, and two with nothing in common score 0%.",
    ],
  },
  "history.clock": {
    title: "How start times are read",
    intro: [
      "The hour comes from the computer's clock when you played, where Serato recorded its time zone. Otherwise Overtone uses this computer's time zone.",
    ],
  },
  "history.owned": {
    title: "How plays compare with your library",
    intro: [
      "One bar is the share of your plays, the other the share of the tracks in your library. If you played your library evenly the two would match. Tracks you own but added recently have had less time to be played.",
      "A tag is compared only if at least half of your plays and half of your library have it.",
    ],
  },
  "history.together": {
    title: "How tracks played together are found",
    intro: [
      "Overtone takes every two tracks that were each in at least 3 sets, and works out how many sets they'd share if one track's sets were drawn again at random, with long sets more likely. A pair is listed if it shares at least 3 sets and luck would do that less than once in 1,000 tries.",
      "With thousands of pairs to test, a few can pass by luck, so the number expected is shown beside the number found. Tracks you played a lot in the same few months also end up together. Read these as leads.",
    ],
  },
} satisfies Record<string, Explanation>;

export type InfoTopic = keyof typeof EXPLANATIONS;

export function explanationOf(topic: InfoTopic): Explanation {
  return EXPLANATIONS[topic];
}
