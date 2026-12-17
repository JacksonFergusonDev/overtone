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
  "visualizer.oscilloscope": {
    title: "How Oscilloscope works",
    intro: [
      "An instrument that shows the sound itself. It draws the playing waveform like a lab oscilloscope, triggered on each cycle so steady notes hold still. The glass keeps a short afterglow, so a repeating note builds up brighter than a passing one.",
      "Below it the same sound is split into four frequency bands, from sub-bass to treble, so you can see which part of the mix is moving. It never draws anything the audio doesn't contain.",
    ],
  },
  "visualizer.subwoofer": {
    title: "How Speaker works",
    intro: [
      "A three-way tower speaker in a dark room. Each driver moves with its own part of the sound, split like a real crossover, and blurs across as far as its cone traveled. Heavy bass pushes the dust in front of the subwoofer.",
    ],
    list: [
      {
        label: "Tweeter",
        text: "Above 2.2 kHz: hats, cymbals, and the air on top.",
      },
      {
        label: "Woofer",
        text: "140 Hz to 2.2 kHz: bass lines, vocals, synths, snares.",
      },
      { label: "Subwoofer", text: "Below 140 Hz: sub-bass and kicks." },
    ],
  },
  "visualizer.fractalJulia": {
    title: "How Fractal (Julia) works",
    intro: [
      `A Julia set drawn as one thread of light around a dark body, with glowing gas in its folds. On the bar grid it bends from one shape into the next: spiral scrolls, a chain of bubbles, a jagged dragon, and a four-leafed clover. ${VISUALIZER_REACTS}`,
    ],
    list: [
      {
        label: "Kick",
        text: "A wave runs out from the heart of each chamber into its folds.",
      },
      {
        label: "Bass",
        text: "The thread thickens and its glow ripples at the note's pitch.",
      },
      {
        label: "Snare or clap",
        text: "A flare bursts off one spot on the thread.",
      },
      { label: "Hats", text: "Glints along the thread." },
      {
        label: "Downbeat",
        text: "A ring of light closes in on the thread from outside.",
      },
      {
        label: "Build",
        text: "The folds smooth out and the light drains into the hearts.",
      },
      {
        label: "Drop",
        text: "The folds burst back open and throw off a shell of light.",
      },
    ],
  },
  "visualizer.speakerXray": {
    title: "How Speaker (X-ray) works",
    intro: [
      "An X-ray side view of a three-way speaker cabinet. The cabinet stays sharp while each driver moves with its own part of the sound.",
    ],
    list: [
      { label: "Tweeter", text: "Hats and other highs." },
      { label: "Woofer", text: "The mids: vocals, synths, snares." },
      { label: "Subwoofer", text: "Sub-bass and kicks." },
    ],
  },
} satisfies Record<string, Explanation>;

export type InfoTopic = keyof typeof EXPLANATIONS;

export function explanationOf(topic: InfoTopic): Explanation {
  return EXPLANATIONS[topic];
}
