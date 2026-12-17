import {
  Pause,
  Play,
  ScanSearch,
  SkipBack,
  SkipForward,
  Volume2,
  VolumeX,
} from "lucide-react";
import { useEffect } from "react";
import { formatClock, trackTitle } from "../lib/format";
import { ensureMusicMap, useMusicMapsReady } from "../store/musicMaps";
import { goTo } from "../store/actions";
import { useLibrary } from "../store/library";
import {
  setVolume,
  skip,
  toggleMute,
  togglePlay,
  usePlayer,
} from "../store/player";
import { closeTrackInspect, openTrackInspect, useUi } from "../store/ui";
import { Waveform } from "./Waveform";
import { VisualizerIcon } from "./icons";

/** Transport controls, native Rust playback status, and waveform scrubber. */
export function PlayerBar() {
  const currentId = usePlayer((s) => s.currentId);
  const currentCheckId = usePlayer((s) => s.currentCheckId);
  const currentCheckTitle = usePlayer((s) => s.currentCheckTitle);
  const currentCheckSubtitle = usePlayer((s) => s.currentCheckSubtitle);
  const playing = usePlayer((s) => s.playing);
  const position = usePlayer((s) => s.position);
  const duration = usePlayer((s) => s.duration);
  const volume = usePlayer((s) => s.volume);
  const error = usePlayer((s) => s.error);
  const downloading = usePlayer((s) => s.downloading);
  const view = useUi((s) => s.view);
  const inspectedTrackId = useUi((s) => s.inspectedTrackId);
  const track = useLibrary((s) =>
    currentId === null ? undefined : s.tracks.get(currentId),
  );
  const mapsReady = useMusicMapsReady();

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
              ) : downloading ? (
                "Downloading from your Mac…"
              ) : (
                (track.tags.artist ?? "")
              )}
            </span>
          </>
        ) : currentCheckId !== null && currentCheckTitle ? (
          <>
            <span className="np-title truncate" title={currentCheckTitle}>
              {currentCheckTitle}
            </span>
            <span className="np-artist truncate">
              {error ? (
                <span className="error-text">{error}</span>
              ) : (
                (currentCheckSubtitle ?? "Quality check")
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
      <Waveform trackId={currentId} checkId={currentCheckId} />
      <span className="clock num" aria-label="Duration">
        {formatClock(duration)}
      </span>
      <button
        type="button"
        className={`icon-button${view === "inspect" && currentId !== null && inspectedTrackId === currentId ? " active" : ""}`}
        aria-label="Inspect playing track"
        title="Inspect playing track (Shift+I)"
        disabled={currentId === null}
        onClick={() => {
          if (currentId === null) return;
          if (view === "inspect" && inspectedTrackId === currentId) {
            closeTrackInspect();
          } else {
            openTrackInspect(currentId);
          }
        }}
      >
        <ScanSearch size={16} aria-hidden="true" />
      </button>
      <button
        type="button"
        className={`icon-button${view === "visualizer" ? " active" : ""}`}
        aria-label="Open 3D Visualizer"
        title="3D Visualizer"
        onClick={() => goTo(view === "visualizer" ? "library" : "visualizer")}
      >
        <VisualizerIcon size={16} aria-hidden="true" />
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
