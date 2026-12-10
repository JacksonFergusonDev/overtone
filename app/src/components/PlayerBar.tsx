import {
  Pause,
  Play,
  SkipBack,
  SkipForward,
  Sparkles,
  Volume2,
  VolumeX,
} from "lucide-react";
import { useEffect } from "react";
import { formatClock, trackTitle } from "../lib/format";
import { useAppleFeatureReady } from "../store/apple";
import { ensureMusicMap } from "../store/musicMaps";
import { goTo } from "../store/actions";
import { useLibrary } from "../store/library";
import {
  setVolume,
  skip,
  toggleMute,
  togglePlay,
  usePlayer,
} from "../store/player";
import { useUi } from "../store/ui";
import { Waveform } from "./Waveform";

/** Transport controls, native Rust playback status, and waveform scrubber. */
export function PlayerBar() {
  const currentId = usePlayer((s) => s.currentId);
  const playing = usePlayer((s) => s.playing);
  const position = usePlayer((s) => s.position);
  const duration = usePlayer((s) => s.duration);
  const volume = usePlayer((s) => s.volume);
  const error = usePlayer((s) => s.error);
  const view = useUi((s) => s.view);
  const track = useLibrary((s) =>
    currentId === null ? undefined : s.tracks.get(currentId),
  );
  const mapsReady = useAppleFeatureReady("music_understanding");

  // The scrubber's sections and lanes, and the phrase and section jumps,
  // come from the playing track's map (analyzed now if it has none).
  useEffect(() => {
    if (currentId !== null && mapsReady) void ensureMusicMap(currentId);
  }, [currentId, mapsReady]);

  return (
    <footer className="player" aria-label="Player">
      <div className="transport">
        <button
          type="button"
          className="icon-button"
          aria-label="Previous track (K)"
          onClick={() => skip(-1)}
        >
          <SkipBack size={16} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="icon-button play-button"
          aria-label={playing ? "Pause (Space)" : "Play (Space)"}
          onClick={togglePlay}
        >
          {playing ? (
            <Pause size={18} aria-hidden="true" />
          ) : (
            <Play size={18} aria-hidden="true" />
          )}
        </button>
        <button
          type="button"
          className="icon-button"
          aria-label="Next track (J)"
          onClick={() => skip(1)}
        >
          <SkipForward size={16} aria-hidden="true" />
        </button>
      </div>
      <div className="now-playing">
        {track ? (
          <>
            <span className="np-title truncate" title={trackTitle(track)}>
              {trackTitle(track)}
            </span>
            <span
              className="np-artist truncate"
              title={track.tags.artist ?? ""}
            >
              {error ? (
                <span className="error-text">{error}</span>
              ) : (
                (track.tags.artist ?? "")
              )}
            </span>
          </>
        ) : (
          <span className="dim">Nothing playing</span>
        )}
      </div>
      <span className="clock num" aria-label="Position">
        {formatClock(position)}
      </span>
      <Waveform trackId={currentId} />
      <span className="clock num" aria-label="Duration">
        {formatClock(duration)}
      </span>
      <button
        type="button"
        className={`icon-button${view === "visualizer" ? " active" : ""}`}
        aria-label="Open 3D Visualizer"
        title="3D Visualizer"
        onClick={() => goTo(view === "visualizer" ? "library" : "visualizer")}
      >
        <Sparkles size={16} aria-hidden="true" />
      </button>
      <div className="volume">
        <button
          type="button"
          className="icon-button"
          aria-label={volume === 0 ? "Unmute" : "Mute"}
          onClick={toggleMute}
        >
          {volume === 0 ? (
            <VolumeX size={16} aria-hidden="true" />
          ) : (
            <Volume2 size={16} aria-hidden="true" />
          )}
        </button>
        <input
          type="range"
          min={0}
          max={1}
          step={0.01}
          value={volume}
          aria-label="Volume"
          onChange={(event) => setVolume(Number(event.target.value))}
        />
      </div>
    </footer>
  );
}
