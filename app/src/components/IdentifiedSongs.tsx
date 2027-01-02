import { X } from "lucide-react";
import { useEffect } from "react";
import type { IdentifiedSong } from "../bindings/IdentifiedSong";
import { formatClock } from "../lib/format";
import { trackSearches, webUrl } from "../lib/setMetadata";
import {
  chooseIdentifyProvider,
  loadIdentifyProvider,
  songName,
  songSpeed,
  useIdentify,
} from "../store/identify";
import { updateSetNotes } from "../store/sets";
import { useUi } from "../store/ui";
import { SetWebLink } from "./SetWebLink";

/** The songs found in a set, with places to look them up. */
export function IdentifiedSongs({
  path,
  songs,
  onJump,
}: {
  path: string;
  songs: IdentifiedSong[];
  onJump: (seconds: number) => void;
}) {
  if (!songs.length) return null;
  return (
    <section className="sets-section" aria-labelledby="set-identified">
      <h3 id="set-identified">Identified songs</h3>
      <p className="dim small">
        These aren't always right, so check them by ear. Remixes and bootlegs
        often come back as the original. Unreleased songs can't be identified.
      </p>
      <ul className="sets-chapters">
        {songs.map((song) => {
          const name = songName(song);
          const speed = songSpeed(song);
          const page = song.url ? webUrl(song.url) : undefined;
          return (
            <li key={`${song.heard_at_sec}:${name}`}>
              <button
                type="button"
                className="sets-jump"
                onClick={() => onJump(song.heard_at_sec)}
              >
                <span className="num">{formatClock(song.heard_at_sec)}</span>{" "}
                <span>
                  {name}
                  {speed && (
                    <>
                      {" "}
                      <span className="dim small sets-speed">{speed}</span>
                    </>
                  )}
                </span>
              </button>
              <button
                type="button"
                className="icon-button sets-lookup-button"
                aria-label={`Remove ${name}`}
                onClick={() =>
                  updateSetNotes(path, {
                    identified: songs.filter((other) => other !== song),
                  })
                }
              >
                <X size={16} aria-hidden="true" />
              </button>
              <div className="sets-lookup">
                {page && <SetWebLink href={page}>Shazam</SetWebLink>}
                {trackSearches(`${song.artist} ${song.title}`).map(
                  ([service, url, preferApp]) => (
                    <SetWebLink key={service} href={url} preferApp={preferApp}>
                      {service}
                    </SetWebLink>
                  ),
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

export function IdentifyCard() {
  const visible = useUi((state) => state.view === "settings");
  const provider = useIdentify((state) => state.provider);

  useEffect(() => {
    if (visible) void loadIdentifyProvider();
  }, [visible]);

  return (
    <section className="card" aria-labelledby="settings-identify">
      <header className="card-header">
        <div>
          <h2 id="settings-identify">Song identification</h2>
          <p className="dim">
            Names the song playing in a DJ set when you choose Identify song in
            Sets.
          </p>
        </div>
      </header>
      <label className="checkbox">
        <input
          type="checkbox"
          checked={provider !== null}
          onChange={(event) =>
            void chooseIdentifyProvider(event.target.checked ? "shazam" : null)
          }
        />
        Identify songs with Shazam
      </label>
      <p className="dim small">
        Sends an audio fingerprint of a few seconds, never the audio, file
        names, or your location. Shazam doesn't officially offer this to other
        apps, so it can stop working at any time.
      </p>
      <p className="dim small">
        Results aren't always right, and unreleased songs can't be identified.
      </p>
    </section>
  );
}
