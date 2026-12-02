# Metadata fixtures

Recorded MusicBrainz responses (the API is never called from tests).

- `mb_search.json`, `mb_recording.json`, `mb_release.json`: Daft Punk, "One More Time", recorded November 2026.
- `mb_titanium_search.json`: recording search for "Titanium" by David Guetta (15 recordings: the album track, DJ-mix excerpts, language versions), recorded December 2026.
- `mb_titanium_remix_search.json`: recording search for "Titanium (Alesso remix)".
- `mb_titanium_recording.json`: the album recording with its 25 releases: the 2011 album in several countries and formats (one a vinyl release dated only "2011" with track "B6"), then compilations.
- `mb_alesso_recording.json`: the Alesso remix recording: remix singles from 2011 and two 2012 compilations.

The Titanium files had the artist details, aliases, release events, and other fields Overtone doesn't read stripped to keep them small; everything else is as the API returned it.
