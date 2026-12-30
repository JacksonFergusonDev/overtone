import {
  loadAppleFeatures,
  MAP_MODELS_SIZE,
  useApple,
  useAppleFeatureReady,
} from "../store/apple";
import { useMusicMapsReady } from "../store/musicMaps";
import type { AppleFeature, AppleFeatures } from "../lib/types";
import { runMusicMap } from "../store/jobRunners";
import { useJobs } from "../store/jobs";
import { useLibrary } from "../store/library";
import { BackgroundProgress } from "./FilesSettings";
import { InfoButton } from "./InfoButton";
import { isAndroid } from "../lib/platform";

const NAMES: Record<keyof AppleFeatures, string> = {
  music_understanding: "Music Understanding",
  foundation_models: "Apple Intelligence",
};

const FALLBACK: Record<"setup" | "failed", string> = {
  setup: "Waiting on macOS before this can be used.",
  failed: "This Mac should support it, but it isn't working.",
};

/**
 * Explains Apple features this Mac should support but can't use yet. Shown
 * only when there is one: on Macs without the frameworks, and when
 * everything works, there is nothing to say.
 */
export function AppleCard() {
  const features = useApple((s) => s.features);
  const checking = useApple((s) => s.checking);
  if (!features) return null;
  const problems = (
    Object.entries(features) as [keyof AppleFeatures, AppleFeature][]
  ).filter(([, f]) => f.state === "setup" || f.state === "failed");
  if (problems.length === 0) return null;

  return (
    <section className="card" aria-labelledby="settings-apple">
      <header className="card-header">
        <div>
          <h2 id="settings-apple">Apple on-device features</h2>
          <p className="dim">
            This Mac supports these, so Overtone will offer them once they work.
            Until then they stay hidden.
          </p>
        </div>
      </header>
      <dl className="facts">
        {problems.map(([name, feature]) => (
          <div key={name}>
            <dt>{NAMES[name]}</dt>
            <dd>
              {feature.message ?? FALLBACK[feature.state as "setup" | "failed"]}
            </dd>
          </div>
        ))}
      </dl>
      <div className="details-actions">
        <button
          type="button"
          disabled={checking}
          onClick={() => void loadAppleFeatures(true)}
        >
          {checking ? "Checking…" : "Check again"}
        </button>
      </div>
    </section>
  );
}

/**
 * Maps the library with Apple's Music Understanding on macOS 27+, or
 * Overtone's cross-platform on-device models (Beat This!, Open-Unmix, and
 * YAMNet) elsewhere.
 */
export function MusicMapCard() {
  const appleReady = useAppleFeatureReady("music_understanding");
  const mapsReady = useMusicMapsReady();
  const busy = useJobs((s) => s.background.running || s.audit.running);
  const mapping = useJobs(
    (s) =>
      s.background.running &&
      (s.background.kind === "music" || s.background.kind === "grids"),
  );
  const mapped = useLibrary((s) => s.music.size);
  const present = useLibrary((s) => {
    let count = 0;
    for (const track of s.tracks.values()) {
      if (track.missing_since === null) count += 1;
    }
    return count;
  });
  if (!mapsReady) return null;
  return (
    <section className="card" aria-labelledby="settings-music-map">
      <header className="card-header">
        <div>
          <div className="heading-with-info">
            <h2 id="settings-music-map">Track maps</h2>
            <InfoButton topic="trackMaps" />
          </div>
          <p className="dim">
            {appleReady
              ? "Apple's Music Understanding finds each track's sections, where the vocals and drums play, and its tempo, for the Intro and Outro columns and filters. Overtone then checks its beat grid against its own beat finder and marks the tracks to check by ear. A few seconds a track; it only reads your files and never writes to them or to DJ apps."
              : `Overtone's on-device models find each track's sections, where the vocals, drums, and bass play, and its tempo, for the Intro and Outro columns, stem lanes, and filters. Downloads about ${MAP_MODELS_SIZE} of models on first use; it only reads your files and never writes to them or to DJ apps.`}
          </p>
          {!appleReady && (
            <p className="dim small analysis-note">
              Maps made here are less accurate than Music Understanding's on a
              Mac with macOS 27 or later: some sections are missed and vocals
              often are.
              {isAndroid() &&
                " Tracks from a paired Mac use the Mac's maps when it has them."}{" "}
              <InfoButton topic="analysis.reduced" />
            </p>
          )}
          <p className="dim small num">
            {mapped.toLocaleString()} of {present.toLocaleString()} tracks
            mapped
          </p>
        </div>
        {!mapping && (
          <div className="card-actions">
            <button
              type="button"
              className="btn btn-primary"
              disabled={busy}
              onClick={() => void runMusicMap(null)}
            >
              Map new tracks
            </button>
          </div>
        )}
      </header>
      {mapping && <BackgroundProgress />}
    </section>
  );
}
