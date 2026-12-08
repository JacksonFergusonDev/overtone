# Apple on-device AI spikes

Throwaway Swift programs behind [Apple on-device AI](../../decisions/apple-on-device-ai.md). Not part of the build. Each compiles with `xcrun swiftc -O -parse-as-library <file>.swift -o <name>` on macOS 27 with Xcode 27, and only reads files.

- `music-understanding.swift`: runs a full `MusicUnderstandingSession.analyze()` on each path given and prints one JSON line per track.
- `music-understanding-raw.swift`: dumps the full `Codable` result of each track to `<out>/<n>.json` (`music-understanding-raw <out> <files...>`), including fields the Swift interface hides.
- `characterize.py`: measures those dumps for the [output inventory](../../decisions/music-understanding-outputs.md) (`python3 -I characterize.py <out>`).
- `score.py`: compares those lines with the BPM and key tags Serato wrote (`python3 -I score.py results.jsonl <music folder>`, needs ffprobe).
- `fm-tag-cleanup.swift`: Foundation Models guided generation that splits messy titles into artist, title, mix, featuring, and remixer.
- `fm-search-filter.swift`: Foundation Models turning a typed library search into a structured filter.
- `sound-analysis.swift`: lists the built-in SoundAnalysis classifier's music-related labels.

The 29-track sample was every 40th audio file under `local/music` (`find . -type f` order).
