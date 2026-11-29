import type { ImportCheck, ImportIssue } from "./types";

/** Labels for import check findings (match `ImportIssue::label`). */
export const ISSUE_LABELS: Record<ImportIssue, string> = {
  wrong_extension: "Wrong extension",
  unreadable: "Unreadable structure",
  truncated: "Truncated",
  tag_before_flac: "Tag before FLAC stream",
  repeated_tags: "Repeated tags",
  junk_before_audio: "Junk before audio",
  stream_changes: "Stream changes format",
  length_mismatch: "Wrong length in header",
  unknown_length: "No length in header",
  audio_checksum: "Audio checksum mismatch",
  bad_seek_table: "Bad seek table",
  unusual_format: "Unusual format",
  large_artwork: "Large artwork",
  ape_tag: "APE tag",
  damaged_tag: "Damaged ID3 tag",
  unusual_tag: "Unusual ID3 tag",
  damaged_serato_data: "Damaged Serato data",
  trailing_junk: "Junk after audio",
  lyrics_tag: "Lyrics3 tag",
  bad_info_header: "Bad Xing or Info header",
  bad_flac_metadata: "Invalid FLAC metadata",
  ambiguous_first_frame: "Info frame may shift cues",
};

/** Issues likely to stop an import (`ImportSeverity::Problem`). */
export const IMPORT_PROBLEMS: ReadonlySet<ImportIssue> = new Set<ImportIssue>([
  "wrong_extension",
  "unreadable",
  "truncated",
  "tag_before_flac",
  "repeated_tags",
  "junk_before_audio",
  "stream_changes",
  "damaged_tag",
  "damaged_serato_data",
]);

/** Whether any finding is likely to stop an import. */
export function hasImportProblems(check: ImportCheck): boolean {
  return check.findings.some((f) => IMPORT_PROBLEMS.has(f.issue));
}
