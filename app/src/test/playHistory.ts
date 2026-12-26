import type { HistoryQuery } from "../bindings/HistoryQuery";
import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import { createPlayHistoryMock } from "../dev/playHistoryMock";

const NOW = Date.UTC(2026, 0, 1);

/** The made-up history of `pnpm dev` over the given tracks, or none. */
export function historyOf(
  library: Parameters<typeof createPlayHistoryMock>[0],
) {
  let seed = 7;
  const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  return createPlayHistoryMock(library, random, NOW);
}

/** What the backend answers before anything is imported. */
export function emptyHistory(query: HistoryQuery): PlayHistoryReport {
  return historyOf(() => ({ tracks: [], vibes: [] })).report(query);
}
