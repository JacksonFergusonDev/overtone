# Track maps on phones

Decided December 18, 2026, closing the Android question in [issue 134](https://github.com/JacksonFergusonDev/overtone/issues/134). It records how a phone gets a Track map, and what remains to be measured on a real device.

## Decision

- **A phone uses a desktop's map first and maps on demand only when it has none.** [`fetch_music_map`](../../crates/companion/src/maps.rs) pulls the map of a paired host's track when the catalog lists one the phone hasn't fetched. It keeps the map when it is at least as good as the phone's own, ranked by the algorithm and version list the build accepts, best first, and only when it is for the same audio. Maps are fetched one track at a time when something needs one, and for every track in a pinned Vibe with its downloads, not with the catalog, because a map holds every beat and instrument curve.
- **Nothing new to build for the question "sync precomputed maps?"** Alternative: also push every map with the catalog. Rejected because a whole library of maps would make each sync slow, and the phone only needs maps for tracks it plays or pins. This shipped in [the companion maps change](https://github.com/JacksonFergusonDev/overtone/pull/125).
- **The phone keeps the local `umxhq` + YAMNet path** for tracks the host has no map for (a host without macOS 27 and not yet mapped, or a track that exists only on the phone). That path downloads about 158 MB of models once and runs stem separation on the phone, so its memory, CPU, and heat are what the manual checks below measure. Nothing here has been measured on a phone.
- **The model files come from the `models-umxhq-v1` prerelease**, published by the **Track map models** workflow (`models.yml`) from a reproducible export, not uploaded by hand.

## Consequences

- If the on-device checks show the local path is too heavy, the next step is to gate it (for example only while charging, or only on request), not to remove the host's map sync.
