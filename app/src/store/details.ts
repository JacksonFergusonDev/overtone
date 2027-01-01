import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import type {
  MetadataField,
  MetadataSuggestion,
  TrackDetails,
  TrackId,
} from "../lib/types";
import { notifyError } from "./toasts";

/**
 * Per-track details cache (field sources, suggestions, loudness, integrity,
 * conversion) and field/suggestion edits. Details are cached by track so the
 * inspector draws the last known values at once.
 */
interface DetailsState {
  details: ReadonlyMap<TrackId, TrackDetails>;
}

export const useDetails = create<DetailsState>(() => ({ details: new Map() }));

export function resetDetails(): void {
  useDetails.setState({ details: new Map() });
}

export async function loadDetails(trackId: TrackId): Promise<void> {
  try {
    const found = await backend.trackDetails(trackId);
    useDetails.setState((s) => {
      const next = new Map(s.details);
      next.set(trackId, found);
      return { details: next };
    });
  } catch (error) {
    notifyError(`Couldn't load track details: ${errorMessage(error)}`);
  }
}

/** Reloads every cached track's details, keeping the old ones on screen
 * until the new ones arrive. */
export async function refreshCached(): Promise<void> {
  const ids = [...useDetails.getState().details.keys()];
  await Promise.all(ids.map((id) => loadDetails(id)));
}

export async function setField(
  trackId: TrackId,
  field: MetadataField,
  value: string | null,
): Promise<void> {
  try {
    await backend.setTrackField(trackId, field, value);
  } catch (error) {
    notifyError(`Couldn't save ${field}: ${errorMessage(error)}`);
  }
  await loadDetails(trackId);
}

export async function resetField(
  trackId: TrackId,
  field: MetadataField,
): Promise<void> {
  try {
    await backend.resetTrackField(trackId, field);
  } catch (error) {
    notifyError(`Couldn't reset ${field}: ${errorMessage(error)}`);
  }
  await loadDetails(trackId);
}

export async function decideSuggestion(
  suggestion: MetadataSuggestion,
  decision: "accept" | "replace" | "reject",
): Promise<void> {
  try {
    if (decision === "reject") await backend.rejectSuggestion(suggestion.id);
    else await backend.acceptSuggestion(suggestion.id, decision === "replace");
  } catch (error) {
    notifyError(errorMessage(error));
  }
  await loadDetails(suggestion.track_id);
}
