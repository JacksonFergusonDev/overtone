import { invoke } from "@tauri-apps/api/core";
import type { FieldValue } from "../bindings/FieldValue";
import type { LookupProgress } from "../bindings/LookupProgress";
import type { LookupReport } from "../bindings/LookupReport";
import type { LookupSettings } from "../bindings/LookupSettings";
import type { MetadataField } from "../bindings/MetadataField";
import type { MetadataSuggestion } from "../bindings/MetadataSuggestion";
import type { MirrorReport } from "../bindings/MirrorReport";
import type { SuggestionId } from "../bindings/SuggestionId";
import type { TagWritePlan } from "../bindings/TagWritePlan";
import type { TagWriteProgress } from "../bindings/TagWriteProgress";
import type { TrackDetails } from "../bindings/TrackDetails";
import type { TrackId } from "../bindings/TrackId";
import { channel } from "./invoke";

export const metadataCommands = {
  /** Field sources, pending suggestions, loudness, integrity, conversion. */
  trackDetails: (trackId: TrackId) =>
    invoke<TrackDetails>("track_details", { trackId }),
  /** The DJ's own value; `null` blanks the field on purpose. */
  setTrackField: (
    trackId: TrackId,
    field: MetadataField,
    value: string | null,
  ) => invoke<FieldValue>("set_track_field", { trackId, field, value }),
  /** Drops the DJ's or an accepted lookup's value; the file's shows again. */
  resetTrackField: (trackId: TrackId, field: MetadataField) =>
    invoke<FieldValue>("reset_track_field", { trackId, field }),
  listSuggestions: () => invoke<MetadataSuggestion[]>("list_suggestions"),
  /** `replace` must be true when the field already holds another value. */
  acceptSuggestion: (suggestionId: SuggestionId, replace: boolean) =>
    invoke<FieldValue>("accept_suggestion", { suggestionId, replace }),
  rejectSuggestion: (suggestionId: SuggestionId) =>
    invoke<null>("reject_suggestion", { suggestionId }),
  lookupSettings: () => invoke<LookupSettings>("lookup_settings"),
  /** `null` leaves a value as it is; an empty string removes it. */
  setLookupSettings: (
    acoustidKey: string | null,
    discogsToken: string | null,
    contact: string | null,
  ) =>
    invoke<LookupSettings>("set_lookup_settings", {
      acoustidKey,
      discogsToken,
      contact,
    }),
  /**
   * Looks up the given tracks, or every track not looked up yet for null.
   * Shares the background job slot with audits (`cancelAudit` stops it).
   */
  lookupTracks: (
    trackIds: TrackId[] | null,
    onProgress?: (progress: LookupProgress) => void,
  ) =>
    invoke<LookupReport>("lookup_tracks", {
      trackIds,
      onProgress: channel(onProgress),
    }),
  /** Previews writing your and accepted values into files (null: every
   * track that has some). */
  planTagWrites: (trackIds: TrackId[] | null) =>
    invoke<TagWritePlan[]>("plan_tag_writes", { trackIds }),
  writeTags: (
    trackIds: TrackId[] | null,
    onProgress?: (progress: TagWriteProgress) => void,
  ) =>
    invoke<MirrorReport>("write_tags", {
      trackIds,
      onProgress: channel(onProgress),
    }),
  /** Puts back the values files had before Overtone wrote them. */
  restoreOriginalTags: (trackIds: TrackId[] | null) =>
    invoke<MirrorReport>("restore_original_tags", { trackIds }),
};
