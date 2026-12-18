import { Maximize2, Minimize2 } from "lucide-react";
import {
  type ReactElement,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useHotkeys } from "react-hotkeys-hook";
import { backend } from "../lib/backend";
import {
  BlackHoleIcon,
  FractalIcon,
  type IconProps,
  InkIcon,
  OscilloscopeIcon,
  ParticlesIcon,
  PulsarIcon,
  ShuffleScenesIcon,
  VisualizerIcon,
} from "./icons";
import { gridReviewText, gridSourceTitle, trackTitle } from "../lib/format";
import { VISUALIZER_CREDITS } from "../lib/visualizer/credits";
import { NATIVE_SCENES, VisualizerEngine } from "../lib/visualizer/engine";
import {
  createEmptyFrame,
  evaluateBeatState,
  parseVisualizerFrame,
  SECTION_COLORS_CSS,
  sectionStartBars,
} from "../lib/visualizer/frame";
import {
  setWindowFullscreen,
  watchWindowFullscreen,
} from "../lib/visualizer/fullscreen";
import {
  areaOf,
  NativeStage,
  NO_NATIVE_STAGE,
} from "../lib/visualizer/nativeStage";
import type { LoudnessReference } from "../lib/visualizer/loudness";
import { evaluateMusicState } from "../lib/visualizer/musicMap";
import type { SceneClock } from "../lib/visualizer/sceneMotion";
import { useDetails } from "../store/details";
import { musicMapOf, useMusicMap } from "../store/musicMaps";
import { useLibrary } from "../store/library";
import {
  isCurrentPlaybackRead,
  keepDisplayAwake,
  playbackClock,
  playbackReadRevision,
  seek,
  syncClockFromFrame,
  usePlayer,
} from "../store/player";
import { useUi } from "../store/ui";
import {
  ensureBeatStructure,
  setSceneBars,
  setVisualizerFullscreen,
  setVisualizerScene,
  useVisualizer,
  type VisualizerScene,
} from "../store/visualizer";
import { VisualizerCreditLink } from "./VisualizerCreditLink";
import { InfoButton } from "./InfoButton";
import { StrobeLoader } from "./StrobeLoader";

const SCENES: {
  id: VisualizerScene;
  label: string;
  icon: (props: IconProps) => ReactElement;
}[] = [
  { id: "particles", label: "Particles", icon: ParticlesIcon },
  { id: "blackHole", label: "Black Hole", icon: BlackHoleIcon },
  { id: "pulsar", label: "Pulsar", icon: PulsarIcon },
  { id: "ink", label: "Ink", icon: InkIcon },
  { id: "fractal", label: "Fractal", icon: FractalIcon },
  { id: "oscilloscope", label: "Oscilloscope", icon: OscilloscopeIcon },
];

/** How often to read the playhead while Rust draws the visualizer. */
const NATIVE_CLOCK_MS = 100;

/** Seconds without mouse or keyboard input before fullscreen hides the controls. */
const HUD_IDLE_MS = 2500;

// Hot-swap the Three.js VisualizerEngine in place during `vite` / `tauri dev`
// whenever `engine.ts` or any scene shader module changes, so updated shaders
// appear immediately without restarting the app or interrupting playback.
let EngineClass = VisualizerEngine;
const engineHmrListeners = new Set<() => void>();

interface ViteHot {
  accept(
    dep: string,
    cb: (
      mod: { VisualizerEngine?: typeof VisualizerEngine } | undefined,
    ) => void,
  ): void;
}
const hot = (import.meta as ImportMeta & { hot?: ViteHot }).hot;
if (hot) {
  hot.accept("../lib/visualizer/engine", (mod) => {
    if (mod?.VisualizerEngine) {
      EngineClass = mod.VisualizerEngine;
      for (const listener of engineHmrListeners) listener();
    }
  });
}

/**
 * Full-bleed visualizer driven by Rust NEON FFT + Beat This! Three.js draws
 * most scenes on the canvas; Rust draws the rest behind the page.
 */
export function VisualizerView() {
  const active = useUi((s) => s.view === "visualizer");
  const currentId = usePlayer((s) => s.currentId);
  const playing = usePlayer((s) => s.playing);
  const track = useLibrary((s) =>
    currentId === null ? undefined : s.tracks.get(currentId),
  );
  const scene = useVisualizer((s) => s.scene);
  const sceneBars = useVisualizer((s) => s.sceneBars);
  const fullscreen = useVisualizer((s) => s.fullscreen);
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
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const engineRef = useRef<VisualizerEngine | null>(null);
  /** The scene on screen, which Shuffle picks for itself. */
  const [shownScene, setShownScene] = useState<VisualizerScene | null>(null);
  /** Counts changes to which native visualizers can't start, to redraw. */
  const [, setNativeChanges] = useState(0);
  // One stage for as long as the app runs, like the native view behind it.
  const [nativeStage] = useState(
    () =>
      new NativeStage(
        backend,
        (shown) =>
          document.documentElement.classList.toggle("native-visualizer", shown),
        () => setNativeChanges((changes) => changes + 1),
      ),
  );
  const barBeatRef = useRef<HTMLSpanElement | null>(null);
  const sectionBadgeRef = useRef<HTMLSpanElement | null>(null);
  const nextSectionRef = useRef<HTMLSpanElement | null>(null);
  const playheadRef = useRef<HTMLDivElement | null>(null);
  const [webglError, setWebglError] = useState<string | null>(null);
  const [engineRevision, setEngineRevision] = useState(0);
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
        selection === "shuffle"
          ? (engineRef.current?.currentScene ?? SCENES[0].id)
          : selection;
      const index = SCENES.findIndex(({ id }) => id === current);
      const next = (index + delta + SCENES.length) % SCENES.length;
      setVisualizerScene(SCENES[next].id);
      wakeHud();
    },
    [wakeHud],
  );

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
  useHotkeys(
    "s",
    () => {
      setVisualizerScene(
        useVisualizer.getState().scene === "shuffle"
          ? (engineRef.current?.currentScene ?? SCENES[0].id)
          : "shuffle",
      );
      wakeHud();
    },
    hotkeys,
    [wakeHud],
  );

  // Like a video player, keep the display on while the Visualizer plays.
  const awake = active && playing;
  useEffect(() => {
    keepDisplayAwake(awake);
    return () => keepDisplayAwake(false);
  }, [awake]);

  const loudnessRef = useRef<LoudnessReference | null>(null);
  // Keep the last frame across visits so reopening the view starts from the
  // live audio state rather than one silent frame.
  const [frame] = useState(createEmptyFrame);

  useEffect(() => {
    const bump = () => setEngineRevision((r) => r + 1);
    engineHmrListeners.add(bump);
    return () => {
      engineHmrListeners.delete(bump);
    };
  }, []);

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

  // Initialize Three.js WebGL2 engine (and rebuild seamlessly on Vite HMR).
  useEffect(() => {
    const canvas = canvasRef.current;
    const stage = stageRef.current;
    if (!canvas || !stage) return;

    let engine: VisualizerEngine | null = null;
    try {
      const rect = stage.getBoundingClientRect();
      engine = new EngineClass(
        canvas,
        Math.max(1, rect.width),
        Math.max(1, rect.height),
        backend.paceVisualizer,
      );
      engine.setDrawnElsewhere((scene) => nativeStage.draws(scene));
      engine.setUnusable(
        (scene) =>
          NATIVE_SCENES.has(scene) && nativeStage.unavailable(scene) !== null,
      );
      engine.setScene(useVisualizer.getState().scene);
      engine.setSceneBars(useVisualizer.getState().sceneBars);
      engine.setLoudnessReference(loudnessRef.current);
      engineRef.current = engine;
      nativeStage.place(areaOf(stage));
    } catch (err) {
      const msg =
        err instanceof Error ? err.message : "WebGL2 context unavailable";
      queueMicrotask(() => setWebglError(msg));
      return;
    }

    const observer =
      typeof ResizeObserver !== "undefined"
        ? new ResizeObserver((entries) => {
            const rect = entries[0]?.contentRect;
            if (rect && rect.width > 0 && rect.height > 0) {
              engine?.resize(rect.width, rect.height);
              nativeStage.place(areaOf(stage));
            }
          })
        : null;
    observer?.observe(stage);

    return () => {
      observer?.disconnect();
      engineRef.current = null;
      engine?.dispose();
    };
  }, [engineRevision, nativeStage]);

  // Start loudness-reactive scenes in this track's audited loudness range.
  // Uses cached details when the inspector already loaded them, and never
  // toasts: tracks without an audit simply learn their range as they play.
  useEffect(() => {
    let cancelled = false;
    const apply = (reference: LoudnessReference | null) => {
      if (cancelled) return;
      loudnessRef.current = reference;
      engineRef.current?.setLoudnessReference(reference);
    };
    const fromDetails = (
      loudness: {
        integrated_lufs: number | null;
        loudness_range_lu: number | null;
      } | null,
    ): LoudnessReference | null =>
      loudness?.integrated_lufs == null
        ? null
        : {
            integratedLufs: loudness.integrated_lufs,
            rangeLu: loudness.loudness_range_lu ?? 6,
          };
    apply(null);
    if (currentId !== null) {
      const cached = useDetails.getState().details.get(currentId);
      if (cached) {
        apply(fromDetails(cached.loudness));
      } else {
        backend
          .trackDetails(currentId)
          .then((details) => apply(fromDetails(details.loudness)))
          .catch(() => {
            // No reference: the normalizer adapts during its warmup.
          });
      }
    }
    return () => {
      cancelled = true;
    };
  }, [currentId]);

  // Switch active 3D scene without rebuilding WebGL context.
  useEffect(() => {
    engineRef.current?.setScene(scene);
  }, [scene]);

  // Apply the same bar interval to scene variations and Shuffle.
  useEffect(() => {
    engineRef.current?.setSceneBars(sceneBars);
  }, [sceneBars]);

  // Pull binary NEON FFT frames on rAF only while the Visualizer view is visible.
  useEffect(() => {
    if (!active) return;

    let rafId = 0;
    let inFlight = false;
    let lastMs = performance.now();
    let lastClockMs = 0;
    let cancelled = false;

    const tick = (nowMs: number) => {
      if (cancelled) return;
      if (engineRef.current?.skipsFrame()) {
        rafId = requestAnimationFrame(tick);
        return;
      }
      const dt = (nowMs - lastMs) / 1000;
      lastMs = nowMs;

      const revision = playbackReadRevision();
      const shown = engineRef.current?.currentScene ?? null;
      nativeStage.want(shown);
      setShownScene(shown);
      if (!inFlight && revision !== null && nativeStage.visible) {
        // Reading a frame uses up its drum hits, so leave those to Rust and
        // ask only where the playhead is.
        if (nowMs - lastClockMs >= NATIVE_CLOCK_MS) {
          lastClockMs = nowMs;
          inFlight = true;
          void backend
            .playerState()
            .then((state) => {
              if (cancelled || !isCurrentPlaybackRead(revision)) return;
              syncClockFromFrame(
                state.position_sec,
                state.duration_sec,
                state.playing,
                state.ended,
              );
            })
            .catch(() => undefined)
            .finally(() => {
              inFlight = false;
            });
        }
      } else if (!inFlight && revision !== null) {
        inFlight = true;
        void backend
          .visualizerFrame()
          .then((buf) => {
            if (
              !cancelled &&
              buf &&
              isCurrentPlaybackRead(revision) &&
              parseVisualizerFrame(buf, frame)
            ) {
              syncClockFromFrame(
                frame.position,
                frame.duration,
                frame.playing,
                frame.ended,
              );
            }
          })
          .catch(() => {
            // Keep rendering smoothly even if a frame call fails.
          })
          .finally(() => {
            inFlight = false;
          });
      }

      const clock = playbackClock();
      const { currentId: id, playing } = usePlayer.getState();
      const visualizer = useVisualizer.getState();
      const struct = id === null ? undefined : visualizer.structures.get(id);
      const map = musicMapOf(id);
      const beat = evaluateBeatState(struct, clock.position);
      const music = map
        ? evaluateMusicState(
            map,
            clock.position,
            struct?.downbeats.length ? struct.downbeats : undefined,
          )
        : null;

      if (!playing) {
        beat.beatPulse = 0;
        beat.downbeatPulse = 0;
      }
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
      engineRef.current?.renderFrame(dt, frame, beat, sceneClock, music);
      nativeStage.setBeats(struct ?? null);
      if (engineRef.current?.takeLookChange()) nativeStage.nextLook();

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
        const bars = music?.barsToNext ?? null;
        // Count down the last 8 bars, the run-up a DJ counts in.
        if (music?.next && bars !== null && bars > 0 && bars <= 8) {
          const label = `${music.next.kind.toUpperCase()} IN ${bars}`;
          if (nextSectionRef.current.textContent !== label) {
            nextSectionRef.current.textContent = label;
            nextSectionRef.current.style.setProperty(
              "--section-color",
              SECTION_COLORS_CSS[music.next.kind],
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
  }, [active, frame, nativeStage]);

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
  // Only Rust draws these, so when it can't, say why rather than show nothing.
  const nativeProblem =
    creditedScene && NATIVE_SCENES.has(creditedScene)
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
      <canvas ref={canvasRef} className="visualizer-canvas" />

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

      {webglError && (
        <div className="visualizer-fallback" role="status">
          <VisualizerIcon size={24} aria-hidden="true" />
          <p>Visualizer requires WebGL2 ({webglError}).</p>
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
            aria-label="Auto-change"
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
