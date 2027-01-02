import { useRef, type KeyboardEvent, type PointerEvent } from "react";
import {
  barKeyStep,
  clampBassSwap,
  MAX_TRANSITION_BARS,
  moveWindow,
  presetBassSwapBar,
  setWindowEnd,
  setWindowStart,
  transitionWindowBars,
} from "../../lib/quickDouble";
import type { DoublePlan, DoubleTransitionConfig } from "../../lib/types";
import {
  fitAudition,
  patchTransition,
  useQuickDouble,
} from "../../store/quickDouble";

type Handle = "start" | "end" | "window" | "bass";

/**
 * The transition window on the decks' timeline: drag its edges or its middle,
 * and the bass swap.
 */
export function TransitionLane({ plan }: { plan: DoublePlan }) {
  const transition = useQuickDouble((s) => s.transition);
  const bassOwner = useQuickDouble((s) => s.bassOwner);
  const laneRef = useRef<HTMLDivElement | null>(null);
  const drag = useRef<{ handle: Handle; grab: number } | null>(null);

  const [start, end] = transitionWindowBars(transition);
  const preset = presetBassSwapBar(transition, bassOwner);
  const swap = transition.bass_swap_bar ?? preset ?? end;

  const percent = (bar: number) => {
    const sec = plan.drop_timeline_sec + bar * plan.bar_duration_sec;
    const across = sec / Math.max(plan.timeline_duration_sec, 1e-3);
    return Math.max(0, Math.min(100, across * 100));
  };
  const barAt = (clientX: number) => {
    const rect = laneRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return 0;
    const sec =
      ((clientX - rect.left) / rect.width) * plan.timeline_duration_sec;
    return (sec - plan.drop_timeline_sec) / plan.bar_duration_sec;
  };

  const value: Record<Handle, number> = {
    start,
    end,
    window: start,
    bass: swap,
  };
  const moved = (
    handle: Handle,
    bar: number,
  ): Partial<DoubleTransitionConfig> => {
    switch (handle) {
      case "start":
        return setWindowStart(transition, bar);
      case "end":
        return setWindowEnd(transition, bar);
      case "window":
        return moveWindow(transition, bar);
      case "bass":
        return { bass_swap_bar: clampBassSwap(bar) };
    }
  };

  const handleProps = (handle: Handle, label: string) => ({
    "data-handle": handle,
    role: "slider",
    tabIndex: 0,
    "aria-label": label,
    "aria-valuemin": -MAX_TRANSITION_BARS,
    "aria-valuemax": MAX_TRANSITION_BARS,
    "aria-valuenow": value[handle],
    "aria-valuetext": `Bar ${value[handle]}`,
    title: `${label}: drag, or use the arrows (Shift for a bar)`,
  });
  // One set of handlers for the lane; the handle is read off the element.
  const handleOf = (target: EventTarget) =>
    (target as HTMLElement).dataset.handle as Handle | undefined;

  const onKeyDown = (event: KeyboardEvent) => {
    const handle = handleOf(event.target);
    const step = barKeyStep(event);
    if (!handle || step === null) return;
    event.preventDefault();
    event.stopPropagation();
    patchTransition(moved(handle, value[handle] + step));
  };
  const onPointerDown = (event: PointerEvent) => {
    const handle = handleOf(event.target);
    if (!handle) return;
    const element = event.target as HTMLElement;
    event.preventDefault();
    element.focus();
    element.setPointerCapture?.(event.pointerId);
    // The handle keeps its distance from the pointer.
    drag.current = { handle, grab: value[handle] - barAt(event.clientX) };
  };
  const onPointerMove = (event: PointerEvent) => {
    if (!drag.current) return;
    const { handle, grab } = drag.current;
    patchTransition(moved(handle, barAt(event.clientX) + grab), true);
  };
  const endDrag = () => {
    if (!drag.current) return;
    drag.current = null;
    void fitAudition();
  };

  return (
    <div
      className="qd-lane"
      ref={laneRef}
      onKeyDown={onKeyDown}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
    >
      <span className="qd-lane-point" style={{ left: `${percent(0)}%` }} />
      <div
        className="qd-lane-window"
        style={{
          left: `${percent(start)}%`,
          width: `${percent(end) - percent(start)}%`,
        }}
        {...handleProps("window", "Transition position")}
      />
      <div
        className="qd-lane-edge start"
        style={{ left: `${percent(start)}%` }}
        {...handleProps("start", "Transition start")}
      />
      <div
        className="qd-lane-edge end"
        style={{ left: `${percent(end)}%` }}
        {...handleProps("end", "Transition end")}
      />
      <div
        className={`qd-lane-bass${transition.bass_swap_bar === null ? " preset" : ""}`}
        style={{ left: `${percent(swap)}%` }}
        {...handleProps("bass", "Bass swap point")}
      >
        B
      </div>
    </div>
  );
}
