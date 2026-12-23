import {
  ChevronDown,
  ListMusic,
  Music2,
  Pause,
  Play,
  ScanSearch,
  SkipBack,
  SkipForward,
  Volume2,
  VolumeX,
} from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { PHONE_LAYOUT, useMediaQuery } from "../hooks/useMediaQuery";
import { imageSrc } from "../lib/backend";
import { formatClock, trackTitle } from "../lib/format";
import {
  describeTrackMapProgress,
  ensureMusicMap,
  useMusicMapsReady,
  useTrackMapProgress,
} from "../store/musicMaps";
import { selectSet } from "../store/sets";
import { goTo } from "../store/actions";
import { useLibrary } from "../store/library";
import {
  setVolume,
  skip,
  toggleMute,
  togglePlay,
  usePlayer,
} from "../store/player";
import { useQueue } from "../store/queue";
import {
  closeTrackInspect,
  openTrackInspect,
  setQueueOpen,
  toggleVisualizer,
  useUi,
  VIEW_NAMES,
} from "../store/ui";
import { Waveform } from "./Waveform";
import { VisualizerIcon } from "./icons";

function collapsePlayer() {
  useUi.setState({ playerExpanded: false });
}

function MiniPlayer({
  children,
  play,
}: {
  children: ReactNode;
  play: ReactNode;
}) {
  const start = useRef<{ id: number; x: number; y: number } | null>(null);
  const dragged = useRef(false);
  return (
    <footer
      className="player mini-player"
      aria-label="Player"
      onPointerDown={(event) => {
        if (!event.isPrimary || event.button !== 0) return;
        dragged.current = false;
        start.current = {
          id: event.pointerId,
          x: event.clientX,
          y: event.clientY,
        };
      }}
      onPointerCancel={() => {
        start.current = null;
      }}
      onPointerUp={(event) => {
        const origin = start.current;
        if (!origin || origin.id !== event.pointerId) return;
        start.current = null;
        const dx = event.clientX - origin.x;
        const dy = event.clientY - origin.y;
        dragged.current = Math.hypot(dx, dy) > 12;
        if (Math.abs(dx) >= 48 && Math.abs(dx) > Math.abs(dy) * 1.5)
          skip(dx < 0 ? 1 : -1);
      }}
      onClickCapture={(event) => {
        if (dragged.current && event.detail !== 0) {
          event.preventDefault();
          event.stopPropagation();
        }
      }}
    >
      <button
        type="button"
        className="now-playing"
        aria-label="Expand player"
        onClick={() => useUi.setState({ playerExpanded: true })}
      >
        {children}
      </button>
      {play}
    </footer>
  );
}

function Cover({ path }: { path: string | null }) {
  const [failed, setFailed] = useState(false);
  return (
    <div className="player-cover">
      {path && !failed ? (
        <img src={imageSrc(path)} alt="" onError={() => setFailed(true)} />
      ) : (
        <Music2 size="34%" aria-hidden="true" />
      )}
    </div>
  );
}

/** Opens or closes the queue, and counts the tracks in it. */
function QueueButton() {
  const open = useUi((s) => s.queueOpen);
  const count = useQueue((s) => s.entries.length);
  return (
    <button
      type="button"
      className={`icon-button queue-button${open ? " active" : ""}`}
      aria-label={
        count === 0
          ? "Queue"
          : `Queue, ${count.toLocaleString()} ${count === 1 ? "track" : "tracks"}`
      }
      aria-pressed={open}
      title="Queue"
      onClick={() => setQueueOpen(!open)}
    >
      <ListMusic size={16} aria-hidden="true" />
      {count > 0 && (
        <span className="queue-badge num" aria-hidden="true">
          {count > 99 ? "99+" : count}
        </span>
      )}
    </button>
  );
}

/** Transport controls, native Rust playback status, and waveform scrubber. */
export function PlayerBar() {
  const phone = useMediaQuery(PHONE_LAYOUT);
  const expanded = useUi((s) => s.playerExpanded);
  const artwork = usePlayer((s) => s.artwork);
  const mini = phone && !expanded;
  const currentId = usePlayer((s) => s.currentId);
  const currentSet = usePlayer((s) => s.currentSet);
  const currentCheckId = usePlayer((s) => s.currentCheckId);
  const currentCheckTitle = usePlayer((s) => s.currentCheckTitle);
  const currentCheckSubtitle = usePlayer((s) => s.currentCheckSubtitle);
  const playing = usePlayer((s) => s.playing);
  const position = usePlayer((s) => (mini ? 0 : s.position));
  const duration = usePlayer((s) => s.duration);
  const volume = usePlayer((s) => s.volume);
  const error = usePlayer((s) => s.error);
  const downloading = usePlayer((s) => s.downloading);
  const view = useUi((s) => s.view);
  const returnView = useUi((s) => s.visualizerReturnView);
  const inspectedTrackId = useUi((s) => s.inspectedTrackId);
  const track = useLibrary((s) =>
    currentId === null ? undefined : s.tracks.get(currentId),
  );
  useEffect(() => {
    if (!phone && expanded) collapsePlayer();
  }, [phone, expanded]);
  const mapsReady = useMusicMapsReady();
  const mapProgress = useTrackMapProgress(currentId);
  const mapStatus =
    phone && mapProgress ? describeTrackMapProgress(mapProgress) : undefined;

  // The scrubber's sections and lanes, and the phrase and section jumps,
  // come from the playing track's map (analyzed now if it has none).
  useEffect(() => {
    if (currentId !== null && mapsReady) void ensureMusicMap(currentId);
  }, [currentId, mapsReady]);

  const play = (
    <button
      type="button"
      className="icon-button play-button"
      aria-label={playing ? "Pause (Space)" : "Play (Space)"}
      title={phone ? undefined : playing ? "Pause (Space)" : "Play (Space)"}
      onClick={togglePlay}
    >
      {playing ? (
        <Pause size={18} aria-hidden="true" />
      ) : (
        <Play size={18} aria-hidden="true" />
      )}
    </button>
  );
  const info = (
    <>
      {" "}
      {track ? (
        <>
          <span className="np-title truncate" title={trackTitle(track)}>
            {trackTitle(track)}
          </span>
          <span
            className={mapStatus ? "np-artist" : "np-artist truncate"}
            title={mapStatus ? undefined : (track.tags.artist ?? "")}
          >
            {error ? (
              <span className="error-text">{error}</span>
            ) : downloading ? (
              "Downloading from your Mac…"
            ) : mapStatus ? (
              [mapStatus.label, mapStatus.estimate].filter(Boolean).join(" ")
            ) : (
              (track.tags.artist ?? "")
            )}
          </span>
        </>
      ) : currentSet ? (
        <>
          <span className="np-title truncate" title={currentSet.title}>
            {currentSet.title}
          </span>
          <span className="np-artist truncate">
            {error ?? currentSet.tags.artist ?? "DJ set"}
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
    </>
  );
  if (mini) return <MiniPlayer play={play}>{info}</MiniPlayer>;

  return (
    <footer
      className={phone ? "player full-player" : "player"}
      aria-label="Player"
    >
      {phone && (
        <>
          <div className="player-heading">
            <button
              className="icon-button"
              type="button"
              aria-label="Collapse player"
              onClick={collapsePlayer}
            >
              <ChevronDown aria-hidden="true" />
            </button>
            <strong>Now playing</strong>
            <QueueButton />
          </div>
          <Cover key={artwork ?? currentId} path={artwork} />
        </>
      )}
      <div className="transport">
        <button
          type="button"
          className="icon-button"
          aria-label={
            currentSet ? "Previous set chapter (K)" : "Previous track (K)"
          }
          title={currentSet ? "Previous set chapter (K)" : "Previous track (K)"}
          onClick={() => skip(-1)}
        >
          <SkipBack size={16} aria-hidden="true" />
        </button>
        {play}
        <button
          type="button"
          className="icon-button"
          aria-label={currentSet ? "Next set chapter (J)" : "Next track (J)"}
          title={currentSet ? "Next set chapter (J)" : "Next track (J)"}
          onClick={() => skip(1)}
        >
          <SkipForward size={16} aria-hidden="true" />
        </button>
      </div>
      <div className="now-playing">
        {info}
        {phone && track?.tags.album && (
          <span className="dim truncate">{track.tags.album}</span>
        )}
      </div>
      <span className="clock num" aria-label="Position">
        {formatClock(position)}
      </span>
      <Waveform
        trackId={currentId}
        checkId={currentCheckId}
        setPath={currentSet?.path}
      />
      <span className="clock num" aria-label="Duration">
        {formatClock(duration)}
      </span>
      <button
        type="button"
        className={`icon-button${view === "inspect" && currentId !== null && inspectedTrackId === currentId ? " active" : ""}`}
        aria-label={currentSet ? "Open playing set" : "Inspect playing track"}
        title={
          currentSet ? "Open playing set" : "Inspect playing track (Shift+I)"
        }
        disabled={currentId === null && !currentSet}
        onClick={() => {
          if (currentSet) {
            selectSet(currentSet.path);
            goTo("sets");
            return;
          }
          if (currentId === null) return;
          if (phone) collapsePlayer();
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
        aria-pressed={view === "visualizer"}
        title={
          view === "visualizer"
            ? `Back to ${VIEW_NAMES[returnView]}`
            : "Visualizer"
        }
        onClick={toggleVisualizer}
      >
        <VisualizerIcon size={16} aria-hidden="true" />
      </button>
      {!phone && <QueueButton />}
      <div className="volume">
        <button
          type="button"
          className="icon-button"
          aria-label={volume === 0 ? "Unmute" : "Mute"}
          title={volume === 0 ? "Unmute" : "Mute"}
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
