import type { OpenDialogOptions } from "@tauri-apps/plugin-dialog";
import { plural } from "../lib/format";
import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import { open } from "../lib/fileDialog";
import type {
  CheckFailure,
  CheckPhase,
  CheckProgress,
  CheckReport,
  CheckedFile,
  QualityVerdict,
  SpectrogramImage,
  TrackForensics,
  WaveformPeaks,
} from "../lib/types";
import { notify, notifyError } from "./toasts";

export type CheckFilter = "all" | "flagged" | QualityVerdict;

export interface CheckState {
  /** Counts checks: item ids start at 1 again in each one. */
  session: number;
  running: boolean;
  phase: CheckPhase | null;
  done: number;
  total: number;
  current: string | null;
  items: CheckedFile[];
  failures: CheckFailure[];
  report: CheckReport | null;
  filter: CheckFilter;
  inspectedId: number | null;
  spectrograms: Map<string, SpectrogramImage>;
  loadingSpectrograms: Set<string>;
  forensics: Map<number, TrackForensics>;
  loadingForensics: Set<number>;
  waveforms: Map<number, WaveformPeaks | null>;
}

const initialState: CheckState = {
  session: 0,
  running: false,
  phase: null,
  done: 0,
  total: 0,
  current: null,
  items: [],
  failures: [],
  report: null,
  filter: "all",
  inspectedId: null,
  spectrograms: new Map(),
  loadingSpectrograms: new Set(),
  forensics: new Map(),
  loadingForensics: new Set(),
  waveforms: new Map(),
};

export const useCheck = create<CheckState>(() => initialState);

/** A cleared state for the next session, whose ids mean other files. */
function nextSession(): CheckState {
  inFlightSpectrograms.clear();
  inFlightForensics.clear();
  return {
    ...initialState,
    session: useCheck.getState().session + 1,
    spectrograms: new Map(),
    loadingSpectrograms: new Set(),
    forensics: new Map(),
    loadingForensics: new Set(),
    waveforms: new Map(),
  };
}

/** Updates the store unless a newer session has replaced `session`. */
function updateSession(
  session: number,
  update: (state: CheckState) => Partial<CheckState>,
): void {
  useCheck.setState((state) =>
    state.session === session ? update(state) : state,
  );
}

export function resetCheck(): void {
  useCheck.setState(nextSession(), true);
}

export function checkSpectrogramKey(itemId: number, log: boolean): string {
  return `check:${itemId}:${log ? "log" : "lin"}`;
}

export function isArchivePath(path: string): boolean {
  const lower = path.toLowerCase();
  return lower.endsWith(".zip") || lower.endsWith(".7z");
}

/**
 * Whether dropping `path` anywhere opens **Check**. That includes `.rar`, which
 * Overtone can't open, because **Check** explains what to do with it.
 */
export function isCheckDropPath(path: string): boolean {
  return isArchivePath(path) || path.toLowerCase().endsWith(".rar");
}

export function isFlaggedVerdict(verdict: QualityVerdict): boolean {
  return verdict === "warning" || verdict === "suspect";
}

export function filteredCheckItems(
  items: readonly CheckedFile[],
  filter: CheckFilter,
): CheckedFile[] {
  if (filter === "all") return [...items];
  if (filter === "flagged") {
    return items.filter((item) => isFlaggedVerdict(item.report.verdict));
  }
  return items.filter((item) => item.report.verdict === filter);
}

export function setCheckFilter(filter: CheckFilter): void {
  useCheck.setState({ filter });
}

export function openCheckInspect(itemId: number): void {
  useCheck.setState({ inspectedId: itemId });
}

export function closeCheckInspect(): void {
  useCheck.setState({ inspectedId: null });
}

export function stepCheckInspect(delta: -1 | 1): void {
  const { items, filter, inspectedId } = useCheck.getState();
  if (inspectedId === null) return;
  const visible = filteredCheckItems(items, filter);
  const idx = visible.findIndex((item) => item.id === inspectedId);
  if (idx < 0) return;
  const next = visible[idx + delta];
  if (next) useCheck.setState({ inspectedId: next.id });
}

/** Checks `paths`. `unread` lists picked files that are already known to fail. */
export async function runCheck(
  paths: string[],
  unread: CheckFailure[] = [],
): Promise<void> {
  if (paths.length === 0) return;
  if (useCheck.getState().running) {
    notify("A quality check is already running.");
    return;
  }

  useCheck.setState({
    ...nextSession(),
    running: true,
    phase: "discovering",
    failures: unread,
  });

  try {
    const report = await backend.checkPaths(
      paths,
      (progress: CheckProgress) => {
        useCheck.setState((state) => {
          const nextItems = progress.item
            ? [...state.items, progress.item].sort((a, b) => a.id - b.id)
            : state.items;
          return {
            phase: progress.phase,
            done: progress.done,
            total: progress.total,
            current: progress.current,
            items: nextItems,
          };
        });
      },
    );

    useCheck.setState({
      running: false,
      phase: null,
      done: report.analyzed,
      total: report.analyzed + report.skipped,
      current: null,
      items: report.items,
      failures: [...unread, ...report.failures],
      report,
    });

    if (report.cancelled) {
      notify(`Check stopped after ${plural(report.analyzed, "file")}.`);
    } else if (report.analyzed === 0 && report.failures.length > 0) {
      notifyError(
        report.failures[0]?.reason ?? "Couldn't check selected files",
      );
    } else if (report.analyzed === 0) {
      notify("No supported audio files found.");
    } else {
      const flagged = report.verdicts.warning + report.verdicts.suspect;
      const unreadNote =
        unread.length > 0 ? `, ${unread.length} couldn't be read` : "";
      notify(
        flagged > 0
          ? `Checked ${plural(report.analyzed, "file")}: ${flagged} flagged${unreadNote}`
          : `Checked ${plural(report.analyzed, "file")}: all clear${unreadNote}`,
      );
    }
  } catch (err) {
    useCheck.setState({ running: false, phase: null, current: null });
    notifyError(`Quality check failed: ${errorMessage(err)}`);
  }
}

export async function cancelCheck(): Promise<void> {
  try {
    await backend.cancelCheck();
  } catch (err) {
    notifyError(`Couldn't cancel check: ${errorMessage(err)}`);
  }
}

export async function clearCheck(): Promise<void> {
  try {
    await backend.clearCheck();
  } catch {
    // Ignore errors clearing an empty session.
  }
  resetCheck();
}

const inFlightSpectrograms = new Map<string, Promise<SpectrogramImage>>();

export async function loadCheckSpectrogram(
  itemId: number,
  log: boolean,
): Promise<SpectrogramImage> {
  const key = checkSpectrogramKey(itemId, log);
  const existing = useCheck.getState().spectrograms.get(key);
  if (existing) return existing;
  const inflight = inFlightSpectrograms.get(key);
  if (inflight) return inflight;

  useCheck.setState((state) => {
    const next = new Set(state.loadingSpectrograms);
    next.add(key);
    return { loadingSpectrograms: next };
  });

  const { session } = useCheck.getState();
  const promise = backend
    .checkRenderSpectrogram(itemId, log)
    .then((img) => {
      updateSession(session, (state) => {
        const spectrograms = new Map(state.spectrograms);
        spectrograms.set(key, img);
        const loadingSpectrograms = new Set(state.loadingSpectrograms);
        loadingSpectrograms.delete(key);
        return { spectrograms, loadingSpectrograms };
      });
      return img;
    })
    .catch((err: unknown) => {
      updateSession(session, (state) => {
        const loadingSpectrograms = new Set(state.loadingSpectrograms);
        loadingSpectrograms.delete(key);
        return { loadingSpectrograms };
      });
      throw err;
    })
    .finally(() => {
      if (inFlightSpectrograms.get(key) === promise) {
        inFlightSpectrograms.delete(key);
      }
    });

  inFlightSpectrograms.set(key, promise);
  return promise;
}

const inFlightForensics = new Map<
  number,
  Promise<TrackForensics | undefined>
>();

export async function ensureCheckForensics(
  itemId: number,
): Promise<TrackForensics | undefined> {
  const cached = useCheck.getState().forensics.get(itemId);
  if (cached) return cached;
  const inflight = inFlightForensics.get(itemId);
  if (inflight) return inflight;

  useCheck.setState((state) => {
    const next = new Set(state.loadingForensics);
    next.add(itemId);
    return { loadingForensics: next };
  });

  const { session } = useCheck.getState();
  const promise = backend
    .checkForensics(itemId)
    .then((data) => {
      updateSession(session, (state) => {
        const forensics = new Map(state.forensics);
        forensics.set(itemId, data);
        const loadingForensics = new Set(state.loadingForensics);
        loadingForensics.delete(itemId);
        return { forensics, loadingForensics };
      });
      return data;
    })
    .catch(() => {
      updateSession(session, (state) => {
        const loadingForensics = new Set(state.loadingForensics);
        loadingForensics.delete(itemId);
        return { loadingForensics };
      });
      return undefined;
    })
    .finally(() => {
      if (inFlightForensics.get(itemId) === promise) {
        inFlightForensics.delete(itemId);
      }
    });

  inFlightForensics.set(itemId, promise);
  return promise;
}

export async function loadCheckWaveform(
  itemId: number,
): Promise<WaveformPeaks | null> {
  const existing = useCheck.getState().waveforms;
  if (existing.has(itemId)) return existing.get(itemId) ?? null;
  const { session } = useCheck.getState();
  try {
    const peaks = await backend.checkWaveform(itemId);
    updateSession(session, (state) => {
      const waveforms = new Map(state.waveforms);
      waveforms.set(itemId, peaks);
      return { waveforms };
    });
    return peaks;
  } catch {
    return null;
  }
}

export async function revealCheckFile(itemId: number): Promise<void> {
  try {
    await backend.checkRevealFile(itemId);
  } catch (err) {
    notifyError(`Couldn't reveal file: ${errorMessage(err)}`);
  }
}

const AUDIO_AND_ARCHIVE_EXTENSIONS = [
  "flac",
  "wav",
  "aiff",
  "aif",
  "alac",
  "mp3",
  "aac",
  "m4a",
  "ogg",
  "opus",
  "wma",
  "zip",
  "7z",
];

/** Checks the audio files or archives chosen in the system's dialog. */
export async function chooseCheckFiles(): Promise<void> {
  await checkChosen({
    directory: false,
    title: "Check audio files or archives",
    filters: [
      { name: "Audio & Archives", extensions: AUDIO_AND_ARCHIVE_EXTENSIONS },
    ],
  });
}

/** Checks everything in the folders chosen in the system's dialog. */
export async function chooseCheckFolders(): Promise<void> {
  await checkChosen({
    directory: true,
    title: "Check folder for audio quality",
  });
}

async function checkChosen(options: OpenDialogOptions): Promise<void> {
  const picked: string | string[] | null = await open({
    ...options,
    multiple: true,
  });
  if (!picked) return;
  const paths = Array.isArray(picked) ? picked : [picked];
  if (paths.length > 0) void runCheck(paths);
}
