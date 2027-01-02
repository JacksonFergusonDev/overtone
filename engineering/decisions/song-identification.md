# Song identification

Decided January 1, 2027. Implemented in `crates/identify` (`overtone-identify`), `overtone_audio::analysis::clip`, and `overtone_core::identify`. For using it, see [Identify a song](../../docs/dj-sets.md#identify-a-song).

## Decision

- Name songs in DJ sets with Shazam's catalog, through the endpoint its own apps use, on every platform. It is off until the DJ turns it on, and the app says that it is unofficial.
- Keep the service behind the `SongIdentifier` trait. Everything else (choosing where to listen, limits, storage, the CLI, and the UI) doesn't know which service answers.
- Look songs up only when the DJ asks for one. Overtone doesn't scan a whole set or retry in the background.
- Identify as Overtone, and back off when refused. Don't imitate Shazam's app.

## Options

| Option | Works without setup | Why not, or why |
| --- | --- | --- |
| Shazam's own endpoint | Yes, everywhere | **Chosen.** Free and accurate on the pilot sets. Undocumented, so it can change or be closed to Overtone, and Apple's [media services terms](https://www.apple.com/legal/internet-services/itunes/us/terms.html), which list Shazam, restrict automated access. |
| ShazamKit | Signed Mac app only | The official way to the same catalog. It needs a paid Apple Developer account, the ShazamKit App Service on the App ID, and an embedded provisioning profile, without which [every match fails](https://feeds.bar/engineering/shazamkit-provisioning/). A bare CLI binary can't carry a profile, so it would need a [nested helper app](https://github.com/simifilm/SoundtrackID/pull/28). Overtone has no account yet. |
| [AudD](https://audd.io/) | No, needs the user's token | The best fallback: 300 free requests, then from $5 a month. It takes audio, not a fingerprint. Its terms don't allow sharing a token, so Overtone can't ship one. |
| ACRCloud | No, needs the user's keys | No public price, and the same limits on sharing keys. |
| AcoustID | Yes | [Made for whole files](https://acoustid.org/faq), not excerpts of a mix. |
| A local fingerprint index | Yes | Only knows songs already in the library. |

`songrec-lib` implements the chosen endpoint, but it brings in audio recording (`cpal`, `rodio`), a CLI (`clap`), and `reqwest`, sends a random Android phone's User-Agent and a fixed location, and retries three times by itself. Overtone ports its fingerprint (about 250 lines) and sends its own request.

## Adding or replacing a service

1. Add the service to `IdentifyProvider` in `crates/model`.
2. Implement `SongIdentifier` in `crates/identify`: its limits, the clip length it wants, and one request per call. It gets mono 16 kHz audio, which every option above accepts or can be made from.
3. Return it from `overtone_identify::provider`, and offer it in the settings card.

A service that needs a key reads it like the lookup credentials in `overtone_core::lookup`.

## Limits

Providers never wait or retry. `overtone_core::identify` asks `Pace` before each request and stores its state in the library, so the limits hold across restarts and between the app and the CLI.

- At least 3 s between requests, 60 an hour, and 200 a day. The pilot sent 150 requests 3 s apart without a refusal, so normal use stays well under a rate known to work. The real limit is unknown.
- One lookup is two to four requests, and three when nothing matches (see [Confirming a match](#confirming-a-match)).
- The app runs one lookup at a time. It answers from its own list when a song was already found within 6 s, and doesn't ask again about a moment that gave no match until the playhead moves or the app restarts.
- Silence is never sent.
- Any error status pauses lookups for as long as `Retry-After` asks (1 minute to 7 days). Without one, the pause is 5 minutes for 429 and most others, 1 hour for 401, 403, and 451, and 1 minute for a server error, and it grows fourfold with each refusal in a row, up to a day. The DJ sees when to try again. A lost connection doesn't pause anything.

These limits exist so that Overtone is a light client, not so that it goes unnoticed. Don't add rotating User-Agents, made-up device details, or anything else meant to get around a block. If Shazam refuses Overtone, switch services.

## Confirming a match

Shazam gives no confidence score, and it answers a song it doesn't know with its closest guess. The first version showed the first answer, and on some sets most of those were unrelated songs. So a song is named only when two clips agree: the same recording, and a position in the song that moved on by as much as the recording did, allowing for the playing speed.

A lookup listens to 12 s clips that end at the playhead and 6, 12, and 18 s earlier, and stops as soon as any two agree within 0.25 s. Measured on January 1, 2027:

- **Four sets where the first version was tried** (27 moments, clips at 0, 6, and 12 s back): 24 moments had at least one answer, and 17 had two that agreed. The dropped ones include a Goa trance track and a hard techno track in a UKG set. One named three times always came from the same spot in the song.
- **The pilot sets** (40 chapters, a second clip 6 s away): 15 of 16 sampled matches that the tracklist supports were kept. Of 24 that it doesn't support, 17 were kept, including two of the songs the maintainer confirmed by ear. The others may be right too, because tracklists miss songs.
- Agreeing clips were within 0.03 s of each other. The closest disagreement about the same song was 1.4 s off.

The cost is a few right answers: a loop-based song can match at different repeats, and then no two clips agree. Two clips share half their audio, so a song that samples another can still come back as that other song, and so can a DJ mix that contains it.

`SongMatch::song_sec` carries the position. For a service that doesn't give one, the same recording twice is enough.

## What is sent

The fingerprint (times, frequencies, and strengths of spectrogram peaks), the clip length, the current time, the timezone `UTC`, two random IDs made for that request, and the User-Agent `Overtone/<version>`. Lookups worked without the location that SongRec sends.

## Pilot

On January 1, 2027, 12 s clips from the middle of all 127 chapters of two sets in `local/dj-sets/` (Black Sun Empire at Beats for Love 2025, and Pirapus at Liquicity 2026) were looked up with `songrec-lib`'s fingerprint. Chapters without a match were tried again at a quarter and three quarters. 120 of 127 got a name. Results for the 115 chapters that name a track, compared by title:

| Result | Black Sun Empire (63) | Pirapus (52) | Total |
| --- | --- | --- | --- |
| The chapter's track | 22 | 19 | 41 (36%) |
| A neighboring chapter's track | 22 | 13 | 35 (30%) |
| Another version, or a close title | 6 | 10 | 16 (14%) |
| A track not listed nearby | 12 | 6 | 18 (16%) |
| No match | 1 | 4 | 5 (4%) |

- Long runs of neighboring matches are exactly one chapter behind, so the chapter times are probably off, or the earlier track was still playing. The exact share of wrong names is unknown.
- Shazam named three songs that the tracklist calls "ID". The maintainer confirmed all three by ear. They came out after the set.
- About five matches looked false. Most had a speed unlike the rest of the set, but songs played with key lock look the same, so Overtone shows the speed and doesn't flag anything.
- Both sets are bass music. Other genres are untested.

The port gives the same fingerprints as `songrec-lib` 0.5.4 on all 381 clips, apart from rounding: 73 of 427,572 peaks differ, and 99.3% of the strengths are identical. It takes about 7 ms a clip on an M3. The finished CLI then named all three confirmed songs.
