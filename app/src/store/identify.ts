import { create } from "zustand";
import type { DjSet } from "../bindings/DjSet";
import type { IdentifiedSong } from "../bindings/IdentifiedSong";
import type { IdentifyProvider } from "../bindings/IdentifyProvider";
import { backend, errorMessage } from "../lib/backend";
import { confirmAction } from "./confirm";
import { notesFor, updateSetNotes } from "./sets";
import { notifyError } from "./toasts";

/** Seconds the service listens to, as in the Shazam provider. */
const CLIP_SECONDS = 12;
/** Moments closer than this get the same answer, so they aren't asked twice. */
const SAME_MOMENT = CLIP_SECONDS / 2;

interface IdentifyState {
  /** The chosen service, or null while identification is off. */
  provider: IdentifyProvider | null;
  /** The set being identified. */
  running: string | null;
  /** What the last lookup in each set found, in words. */
  results: ReadonlyMap<string, { text: string; failed: boolean }>;
  /** The last moment in each set without a match. */
  misses: ReadonlyMap<string, number>;
}

export const useIdentify = create<IdentifyState>(() => ({
  provider: null,
  running: null,
  results: new Map(),
  misses: new Map(),
}));

export async function loadIdentifyProvider(): Promise<void> {
  try {
    useIdentify.setState({ provider: await backend.identifyProvider() });
  } catch (error) {
    notifyError(
      `Couldn't read song identification settings: ${errorMessage(error)}`,
    );
  }
}

export async function chooseIdentifyProvider(
  provider: IdentifyProvider | null,
): Promise<boolean> {
  try {
    await backend.setIdentifyProvider(provider);
    useIdentify.setState({ provider });
    return true;
  } catch (error) {
    notifyError(`Couldn't save: ${errorMessage(error)}`);
    return false;
  }
}

export function songName(song: IdentifiedSong): string {
  return song.artist ? `${song.artist} – ${song.title}` : song.title;
}

/** How much faster or slower a song plays than its release, if it's notable. */
export function songSpeed(song: IdentifiedSong): string | null {
  const percent = song.speed_percent ?? 0;
  if (Math.abs(percent) < 0.5) return null;
  return `${Math.abs(percent).toFixed(1)}% ${percent > 0 ? "faster" : "slower"}`;
}

function report(path: string, text: string, failed = false): void {
  useIdentify.setState((state) => ({
    results: new Map(state.results).set(path, { text, failed }),
  }));
}

/** Names the song at `position`, asking to turn identification on first. */
export async function identifySong(
  set: DjSet,
  position: number,
): Promise<void> {
  const { path } = set;
  if (useIdentify.getState().running !== null) return;
  // Held from here so a second click can't start another lookup.
  useIdentify.setState({ running: path });
  try {
    const provider = await backend.identifyProvider();
    useIdentify.setState({ provider });
    if (provider === null) {
      const ok = await confirmAction({
        title: "Identify songs with Shazam?",
        body: "When you choose Identify song, Overtone sends Shazam an audio fingerprint of a few seconds around the playhead. It doesn't send the audio, file names, or your location. Shazam doesn't officially offer this to other apps, so it can stop working at any time. You can turn it off in Settings.",
        confirmLabel: "Turn on",
      });
      if (!ok || !(await chooseIdentifyProvider("shazam"))) return;
    }

    const heardAt = Math.max(0, position - CLIP_SECONDS);
    const known = notesFor(path).identified.find(
      (song) => Math.abs(song.heard_at_sec - heardAt) < SAME_MOMENT,
    );
    if (known) {
      report(path, `Identified: ${songName(known)}`);
      return;
    }
    const miss = useIdentify.getState().misses.get(path);
    if (miss !== undefined && Math.abs(miss - position) < SAME_MOMENT) {
      report(
        path,
        "No match here. Try another moment. Unreleased songs can't be identified.",
      );
      return;
    }

    const song = await backend.identifySetSong(path, position);
    if (!song) {
      useIdentify.setState((state) => ({
        misses: new Map(state.misses).set(path, position),
      }));
      report(
        path,
        "No match. Try another moment. Unreleased songs can't be identified.",
      );
      return;
    }
    const { identified } = notesFor(path);
    if (!identified.some((other) => songName(other) === songName(song)))
      updateSetNotes(path, {
        identified: [...identified, song].sort(
          (a, b) => a.heard_at_sec - b.heard_at_sec,
        ),
      });
    report(path, `Identified: ${songName(song)}`);
  } catch (error) {
    report(path, errorMessage(error), true);
  } finally {
    useIdentify.setState({ running: null });
  }
}
