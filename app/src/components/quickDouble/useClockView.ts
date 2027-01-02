import { useEffect, useRef, useState } from "react";
import { doublePlaybackClock, useQuickDouble } from "../../store/quickDouble";

/**
 * The double's position in seconds, renewed only when `key` of it changes:
 * checked every frame while playing, and exact while paused.
 */
export function useClockView(key: (sec: number) => string): number {
  const playing = useQuickDouble((s) => s.playing);
  const paused = useQuickDouble((s) => (s.playing ? 0 : s.position));
  const [sec, setSec] = useState(() => doublePlaybackClock().position);
  const latest = useRef(key);
  useEffect(() => {
    latest.current = key;
  });

  useEffect(() => {
    if (!playing) return;
    let shown = "";
    let frame = 0;
    const tick = () => {
      const now = doublePlaybackClock().position;
      const next = latest.current(now);
      if (next !== shown) {
        shown = next;
        setSec(now);
      }
      frame = requestAnimationFrame(tick);
    };
    tick();
    return () => cancelAnimationFrame(frame);
  }, [playing]);

  return playing ? sec : paused;
}
