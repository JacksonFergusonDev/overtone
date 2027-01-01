import { Maximize2, Minimize2 } from "lucide-react";
import {
  type ReactElement,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useHotkeys } from "react-hotkeys-hook";
import { useViewCommands } from "../menu/registry";
import {
  BlackHoleIcon,
  FractalIcon,
  type IconProps,
  InkIcon,
  KaleidoscopeIcon,
  OscilloscopeIcon,
  ParticlesIcon,
  PulsarIcon,
  ShuffleScenesIcon,
  VisualizerIcon,
} from "./icons";
import { isMac } from "../lib/platform";
import { gridReviewText, gridSourceTitle, trackTitle } from "../lib/format";
import { VISUALIZER_CREDITS } from "../lib/visualizer/credits";
import {
  evaluateBeatState,
  SECTION_COLORS_CSS,
  sectionStartBars,
} from "../lib/visualizer/beatState";
import {
  setWindowFullscreen,
  watchWindowFullscreen,
} from "../lib/visualizer/fullscreen";
import { appStage, onStageChange } from "../lib/visualizer/appStage";
import { areaOf, NO_NATIVE_STAGE } from "../lib/visualizer/nativeStage";
import { nextSection } from "../lib/visualizer/musicMap";
import { SceneDirector } from "../lib/visualizer/sceneDirector";
import type { SceneClock } from "../lib/visualizer/sceneMotion";
import { musicMapOf, useMusicMap } from "../store/musicMaps";
import { backend } from "../lib/backend";
import { keepDisplayAwake } from "../lib/platform";
import { useLibrary } from "../store/library";
import {
  playbackClock,
  playbackReadRevision,
  playingTrackId,
  seek,
  usePlayer,
} from "../store/player";
import { useUi } from "../store/ui";
import {
  VISUALIZER_ORDER,
  ensureBeatStructure,
  setSceneBars,
  setVisualizerCoverTint,
  setVisualizerFullscreen,
  setVisualizerHdr,
  setVisualizerScene,
  useVisualizer,
  type VisualizerScene,
} from "../store/visualizer";
import { VisualizerCreditLink } from "./VisualizerCreditLink";
import { InfoButton } from "./InfoButton";
import { StrobeLoader } from "./StrobeLoader";

const SCENE_DETAILS: Record<
  VisualizerScene,
  { label: string; icon: (props: IconProps) => ReactElement }
> = {
  particles: { label: "Particles", icon: ParticlesIcon },
  blackHole: { label: "Black Hole", icon: BlackHoleIcon },
  pulsar: { label: "Pulsar", icon: PulsarIcon },
  ink: { label: "Ink", icon: InkIcon },
  fractal: { label: "Fractal", icon: FractalIcon },
  kaleidoscope: { label: "Kaleidoscope", icon: KaleidoscopeIcon },
  oscilloscope: { label: "Oscilloscope", icon: OscilloscopeIcon },
};
const SCENES = VISUALIZER_ORDER.map((id) => ({ id, ...SCENE_DETAILS[id] }));

/** Seconds without mouse or keyboard input before fullscreen hides the controls. */
const HUD_IDLE_MS = 2500;

/**
 * The Visualizer's controls and track timeline. Rust draws the picture behind
 * the page (`crates/visualizer`); the page picks the visualizer and follows
 * the track's bars to know when to change it.
 */
export function VisualizerView() {
  const active = useUi((s) => s.view === "visualizer");
  const currentId = usePlayer(playingTrackId);
  const playing = usePlayer((s) => s.playing);
  const track = useLibrary((s) =>
    currentId === null ? undefined : s.tracks.get(currentId),
  );
  const scene = useVisualizer((s) => s.scene);
  const sceneBars = useVisualizer((s) => s.sceneBars);
  const fullscreen = useVisualizer((s) => s.fullscreen);
  const hdr = useVisualizer((s) => s.hdr);
  const coverTint = useVisualizer((s) => s.coverTint);
  const structure = useVisualizer((s) =>
    currentId === null ? undefined : s.structures.get(currentId),
  );
  const hasMap = useMusicMap(currentId) !== undefined;
  const analyzing = useVisualizer(
    (s) => currentId !== null && s.analyzing.has(currentId),
  );
  const beatError = useVisualizer((s) =>
    currentId === null ? undefined : s.errors.get(currentId),
  );

  const stageRef = useRef<HTMLDivElement | null>(null);
  /** The scene on screen, which Shuffle picks for itself. */
  const [shownScene, setShownScene] = useState<VisualizerScene | null>(null);
  /** Counts changes to which native visualizers can't start, to redraw. */
  const [, setNativeChanges] = useState(0);
  const nativeStage = appStage;
  const [director] = useState(
    () =>
      new SceneDirector(
        SCENES.map(({ id }) => id),
        (id) => nativeStage.unavailable(id) === null,
      ),
  );
  useEffect(
    () => onStageChange(() => setNativeChanges((changes) => changes + 1)),
    [],
  );
  const barBeatRef = useRef<HTMLSpanElement | null>(null);
  const sectionBadgeRef = useRef<HTMLSpanElement | null>(null);
  const nextSectionRef = useRef<HTMLSpanElement | null>(null);
  const playheadRef = useRef<HTMLDivElement | null>(null);
  const [hudIdle, setHudIdle] = useState(false);
  const idleTimerRef = useRef<number | null>(null);

  // Show the controls again on any input, and hide them after a pause while
  // fullscreen so nothing but the visuals is on screen.
  const wakeHud = useCallback(() => {
    setHudIdle(false);
    if (idleTimerRef.current !== null) {
      window.clearTimeout(idleTimerRef.current);
      idleTimerRef.current = null;
    }
    if (useVisualizer.getState().fullscreen) {
      idleTimerRef.current = window.setTimeout(() => {
        idleTimerRef.current = null;
        setHudIdle(true);
      }, HUD_IDLE_MS);
    }
  }, []);

  useEffect(
    () => () => {
      if (idleTimerRef.current !== null) {
        window.clearTimeout(idleTimerRef.current);
      }
    },
    [],
  );

  // Keep the layout in step with the window: leaving fullscreen through the
  // green button or Control-Command-F also brings back the sidebar.
  useEffect(
    () =>
      watchWindowFullscreen((full) => {
        if (!full && useVisualizer.getState().fullscreen) {
          setVisualizerFullscreen(false);
        }
      }),
    [],
  );

  const toggleFullscreen = useCallback(
    (on?: boolean) => {
      const next = on ?? !useVisualizer.getState().fullscreen;
      setVisualizerFullscreen(next);
      // Start fullscreen with the controls showing, then fade them.
      wakeHud();
      void setWindowFullscreen(next).catch(() => {
        // The layout still hides the sidebar and player if the window can't.
      });
    },
    [wakeHud],
  );

  // Leaving the Visualizer (for example with Command-1) ends fullscreen.
  useEffect(() => {
    if (active || !useVisualizer.getState().fullscreen) return;
    setVisualizerFullscreen(false);
    void setWindowFullscreen(false).catch(() => undefined);
  }, [active]);

  const stepScene = useCallback(
    (delta: number) => {
      const selection = useVisualizer.getState().scene;
      const current =
        selection === "shuffle" ? director.currentScene : selection;
      const index = SCENES.findIndex(({ id }) => id === current);
      const next = (index + delta + SCENES.length) % SCENES.length;
      setVisualizerScene(SCENES[next].id);
      wakeHud();
    },
    [director, wakeHud],
  );

  const toggleShuffle = useCallback(() => {
    setVisualizerScene(
      useVisualizer.getState().scene === "shuffle"
        ? director.currentScene
        : "shuffle",
    );
    wakeHud();
  }, [director, wakeHud]);

  useViewCommands(active, {
    "visualizer.next": { run: () => stepScene(1) },
    "visualizer.previous": { run: () => stepScene(-1) },
    "visualizer.shuffle": {
      run: toggleShuffle,
      checked: scene === "shuffle",
    },
    "visualizer.fullscreen": {
      run: () => toggleFullscreen(),
      checked: fullscreen,
    },
  });
  const hotkeys = { scopes: "global", enabled: active, preventDefault: true };
  useHotkeys("f", () => toggleFullscreen(), hotkeys, [toggleFullscreen]);
  useHotkeys(
    "escape",
    () => toggleFullscreen(false),
    { ...hotkeys, enabled: active && fullscreen },
    [toggleFullscreen],
  );
  // Match the typed character, since [ and ] sit on other keys outside US layouts.
  const typed = { ...hotkeys, useKey: true };
  useHotkeys("]", () => stepScene(1), typed, [stepScene]);
  useHotkeys("[", () => stepScene(-1), typed, [stepScene]);
  useHotkeys("s", toggleShuffle, hotkeys, [toggleShuffle]);

  // Like a video player, keep the display on while the Visualizer plays.
  const awake = active && playing;
  useEffect(() => {
    keepDisplayAwake(awake);
    return () => keepDisplayAwake(false);
  }, [awake]);

  // Run Beat This! + structural analysis for each track that loads once the
  // Visualizer has been opened (this view stays mounted after its first
  // visit), so the grid is usually ready before you switch back to it.
  useEffect(() => {
    if (currentId !== null) {
      void ensureBeatStructure(currentId);
    }
  }, [currentId]);

  useEffect(() => {
    void nativeStage.open();
    return () => nativeStage.close();
  }, [nativeStage]);

  useEffect(() => {
    void backend.setNativeHdr(hdr).catch(() => undefined);
  }, [hdr]);

  useEffect(() => {
    void backend.setNativeCoverTint(coverTint).catch(() => undefined);
  }, [coverTint]);

  // Tell Rust where the picture goes.
  useEffect(() => {
    const stage = stageRef.current;
    if (!stage) return;
    const place = () => nativeStage.place(areaOf(stage));
    place();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(place);
    observer.observe(stage);
    return () => observer.disconnect();
  }, [nativeStage]);

  useEffect(() => director.setScene(scene), [director, scene]);
  useEffect(() => director.setSceneBars(sceneBars), [director, sceneBars]);

  // Follow the track while the Visualizer is on screen.
  useEffect(() => {
    if (!active) return;

    let rafId = 0;
    let cancelled = false;

    const tick = () => {
      if (cancelled) return;
      const revision = playbackReadRevision();
      const shown = director.currentScene;
      nativeStage.want(shown, director.shuffled);
      setShownScene(shown);
      const clock = playbackClock();
      const playerState = usePlayer.getState();
      const id = playingTrackId(playerState);
      const { playing } = playerState;
      const visualizer = useVisualizer.getState();
      const struct = id === null ? undefined : visualizer.structures.get(id);
      const map = musicMapOf(id);
      const beat = evaluateBeatState(struct, clock.position);
      const upcoming = map
        ? nextSection(
            map,
            clock.position,
            struct?.downbeats.length ? struct.downbeats : undefined,
          )
        : null;

      const grid = struct?.downbeats.length ? struct.downbeats : struct?.beats;
      let sceneClock: SceneClock | null = null;
      if (
        struct &&
        playing &&
        revision !== null &&
        grid?.length &&
        clock.position >= grid[0]
      ) {
        const sectionIndex = beat.section
          ? struct.sections.indexOf(beat.section)
          : -1;
        const starts = sectionStartBars(struct);
        sceneClock = {
          bar: beat.barNumber,
          playbackRevision: revision,
          sectionStartBar: sectionIndex >= 0 ? starts[sectionIndex] : null,
          nextSectionStartBar:
            sectionIndex >= 0 ? (starts[sectionIndex + 1] ?? null) : null,
        };
      }
      nativeStage.setBeats(struct ?? null);
      nativeStage.setTrack(id, map);
      if (director.advance(sceneClock)) nativeStage.nextLook();

      // Update live HUD refs directly (zero React re-renders per frame).
      if (barBeatRef.current && struct) {
        barBeatRef.current.textContent = `BAR ${beat.barNumber} · ${beat.beatInBar}/4`;
      }
      if (sectionBadgeRef.current) {
        if (beat.section) {
          const kind = beat.section.kind;
          sectionBadgeRef.current.textContent = kind.toUpperCase();
          sectionBadgeRef.current.style.setProperty(
            "--section-color",
            SECTION_COLORS_CSS[kind],
          );
          sectionBadgeRef.current.hidden = false;
        } else {
          sectionBadgeRef.current.hidden = true;
        }
      }
      if (nextSectionRef.current) {
        const bars = upcoming?.barsToNext ?? null;
        // Count down the last 8 bars, the run-up a DJ counts in.
        if (upcoming?.next && bars !== null && bars > 0 && bars <= 8) {
          const label = `${upcoming.next.kind.toUpperCase()} IN ${bars}`;
          if (nextSectionRef.current.textContent !== label) {
            nextSectionRef.current.textContent = label;
            nextSectionRef.current.style.setProperty(
              "--section-color",
              SECTION_COLORS_CSS[upcoming.next.kind],
            );
          }
          nextSectionRef.current.hidden = false;
        } else {
          nextSectionRef.current.hidden = true;
        }
      }
      if (playheadRef.current && clock.duration > 0) {
        const pct = Math.min(
          100,
          Math.max(0, (clock.position / clock.duration) * 100),
        );
        playheadRef.current.style.left = `${pct}%`;
      }

      rafId = requestAnimationFrame(tick);
    };

    rafId = requestAnimationFrame(tick);
    return () => {
      cancelled = true;
      cancelAnimationFrame(rafId);
      nativeStage.want(null);
    };
  }, [active, director, nativeStage]);

  const totalDuration =
    structure?.duration_sec ||
    (track?.properties.duration_ms ? track.properties.duration_ms / 1000 : 0);

  const handleDoubleClick = (event: React.MouseEvent<HTMLDivElement>) => {
    if (
      event.target instanceof Element &&
      event.target.closest("button, select, .visualizer-timeline")
    ) {
      return;
    }
    toggleFullscreen();
  };

  const creditedScene = scene === "shuffle" ? shownScene : scene;
  const credit = creditedScene && VISUALIZER_CREDITS[creditedScene];
  // When Rust can't draw it, say why rather than show nothing.
  const nativeProblem = creditedScene
    ? nativeStage.unavailable(creditedScene)
    : null;
  const nativeLabel = SCENES.find((s) => s.id === creditedScene)?.label;

  return (
    <div
      className={`visualizer-view${fullscreen && hudIdle ? " hud-idle" : ""}`}
      ref={stageRef}
      onDoubleClick={handleDoubleClick}
      onMouseMove={fullscreen ? wakeHud : undefined}
      onMouseDown={fullscreen ? wakeHud : undefined}
    >
      {nativeProblem && (
        <div className="visualizer-fallback" role="status">
          <VisualizerIcon size={24} aria-hidden="true" />
          <p>
            {nativeProblem === NO_NATIVE_STAGE
              ? `${nativeLabel} runs only in the Overtone app on macOS, Windows, Linux, and Android.`
              : `${nativeLabel} couldn't start on this computer's graphics card. Pick another visualizer, or update the graphics driver and try again.`}
          </p>
          {nativeProblem !== NO_NATIVE_STAGE && (
            <>
              <p className="visualizer-fallback-detail">{nativeProblem}</p>
              <button
                type="button"
                className="btn"
                onClick={() => nativeStage.retry()}
              >
                Try again
              </button>
            </>
          )}
        </div>
      )}

      <header className="visualizer-hud-top">
        <div className="visualizer-meta">
          <div className="visualizer-title-row">
            <h2 className="visualizer-title">
              {track ? trackTitle(track) : "Select a track to play"}
            </h2>
            <span
              ref={sectionBadgeRef}
              className="visualizer-section-pill"
              hidden
            />
          </div>
          <div className="visualizer-sub-row">
            {track?.tags.artist && <span>{track.tags.artist}</span>}
            {structure && (
              <>
                <span
                  className="visualizer-chip num"
                  title={gridSourceTitle(structure.model_used)}
                >
                  {structure.bpm > 0
                    ? `${structure.bpm.toFixed(1)} BPM`
                    : "BPM —"}
                </span>
                {structure.grid_review && (
                  <span
                    className="visualizer-chip visualizer-review"
                    title={gridReviewText(structure.grid_review)}
                  >
                    CHECK GRID
                  </span>
                )}
                <span ref={barBeatRef} className="visualizer-chip num">
                  BAR 1 · 1/4
                </span>
                {hasMap && (
                  <span
                    ref={nextSectionRef}
                    className="visualizer-chip num visualizer-next-section"
                    title="Bars until the next section"
                    hidden
                  />
                )}
              </>
            )}
            {analyzing && (
              <span className="visualizer-chip analyzing">
                <StrobeLoader size={13} />
                Analyzing beats &amp; structure…
              </span>
            )}
            {beatError && (
              <span className="visualizer-chip error-text" title={beatError}>
                Beat analysis failed
              </span>
            )}
          </div>
        </div>

        <div className="visualizer-controls-stack">
          <div className="visualizer-controls" role="group" aria-label="Scene">
            {SCENES.map(({ id, label, icon: Icon }) => (
              <button
                key={id}
                type="button"
                className={`visualizer-scene-btn${scene === id ? " active" : ""}`}
                aria-pressed={scene === id}
                onClick={() => setVisualizerScene(id)}
              >
                <Icon size={14} aria-hidden="true" />
                <span>{label}</span>
              </button>
            ))}
            <InfoButton
              topic={
                scene === "shuffle" ? "visualizers" : `visualizer.${scene}`
              }
            />
          </div>
          <div
            className="visualizer-controls visualizer-subcontrols"
            role="group"
            aria-label="Scene options"
          >
            <button
              type="button"
              className={`visualizer-scene-btn${scene === "shuffle" ? " active" : ""}`}
              aria-pressed={scene === "shuffle"}
              onClick={() => setVisualizerScene("shuffle")}
            >
              <ShuffleScenesIcon size={14} aria-hidden="true" />
              <span>Shuffle</span>
            </button>
            <select
              className="visualizer-bar-select"
              aria-label="Change scene every"
              title="Changes start with each section of the track and follow its beat grid"
              value={sceneBars}
              onChange={(event) =>
                setSceneBars(event.currentTarget.value === "16" ? 16 : 8)
              }
            >
              <option value="8">Every 8 bars</option>
              <option value="16">Every 16 bars</option>
            </select>
            <button
              type="button"
              className={`visualizer-scene-btn${coverTint ? " active" : ""}`}
              aria-pressed={coverTint}
              title="Leans the colors toward the track's artwork and key"
              onClick={() => setVisualizerCoverTint(!coverTint)}
            >
              <span>Cover tint</span>
            </button>
            {isMac() && (
              <button
                type="button"
                className={`visualizer-scene-btn${hdr ? " active" : ""}`}
                aria-pressed={hdr}
                title="Lets the brightest light go past white on HDR displays"
                onClick={() => setVisualizerHdr(!hdr)}
              >
                <span>HDR</span>
              </button>
            )}
            <button
              type="button"
              className="visualizer-scene-btn icon-only"
              aria-pressed={fullscreen}
              aria-label={fullscreen ? "Exit fullscreen" : "Fullscreen"}
              title={
                fullscreen ? "Exit fullscreen (F or Esc)" : "Fullscreen (F)"
              }
              onClick={() => toggleFullscreen()}
            >
              {fullscreen ? (
                <Minimize2 size={14} aria-hidden="true" />
              ) : (
                <Maximize2 size={14} aria-hidden="true" />
              )}
            </button>
          </div>
          {credit && <VisualizerCreditLink credit={credit} />}
        </div>
      </header>

      {structure && totalDuration > 0 && (
        <div
          className="visualizer-timeline"
          aria-label="Track structure timeline"
          onClick={(event) => {
            const rect = event.currentTarget.getBoundingClientRect();
            const frac = Math.min(
              1,
              Math.max(
                0,
                (event.clientX - rect.left) / Math.max(1, rect.width),
              ),
            );
            seek(frac * totalDuration);
          }}
        >
          <div className="visualizer-sections-bar">
            {structure.sections.map((sec, idx) => {
              const left = (sec.start_sec / totalDuration) * 100;
              const width = Math.max(
                0.5,
                ((sec.end_sec - sec.start_sec) / totalDuration) * 100,
              );
              return (
                <div
                  key={`${sec.start_sec}-${idx}`}
                  className="visualizer-section-seg"
                  style={{
                    left: `${left}%`,
                    width: `${width}%`,
                    backgroundColor: SECTION_COLORS_CSS[sec.kind],
                    opacity: 0.35 + sec.energy * 0.5,
                  }}
                  title={`${sec.kind} (${Math.round(sec.start_sec)}s – ${Math.round(sec.end_sec)}s)`}
                >
                  {width > 7 && <span>{sec.kind}</span>}
                </div>
              );
            })}
            <div ref={playheadRef} className="visualizer-playhead" />
          </div>
        </div>
      )}
    </div>
  );
}
