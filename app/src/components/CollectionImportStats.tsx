import { useEffect, useState } from "react";
import type { CollectionStats } from "../bindings/CollectionStats";
import { backend } from "../lib/backend";
import { formatBytes } from "../lib/format";

function counts(
  entries: Record<string, number>,
  label: (key: string) => string,
) {
  return Object.entries(entries)
    .sort(
      ([name, count], [other, total]) =>
        total - count || name.localeCompare(other),
    )
    .map(([name, count]) => `${label(name)} (${count.toLocaleString()})`)
    .join(" · ");
}

export function CollectionImportStats({
  revision,
}: {
  revision: number | null;
}) {
  const [open, setOpen] = useState(false);
  const [result, setResult] = useState<{
    revision: number;
    stats: CollectionStats | null;
  }>();
  useEffect(() => {
    if (!open || revision === null) return;
    let current = true;
    void backend.collectionStats(revision).then(
      (stats) => {
        if (current) setResult({ revision, stats });
      },
      () => {
        if (current) setResult({ revision, stats: null });
      },
    );
    return () => {
      current = false;
    };
  }, [open, revision]);

  const latest = result?.revision === revision ? result : undefined;
  const stats = latest?.stats;
  return (
    <details
      className="collection-stats"
      onToggle={(event) => setOpen(event.currentTarget.open)}
    >
      <summary>Library stats</summary>
      {!latest ? (
        <p role="status">Reading preview statistics…</p>
      ) : !stats ? (
        <p role="status">
          Statistics unavailable. Refresh the preview to try again.
        </p>
      ) : (
        <>
          <p>
            <strong>{stats.tracks.toLocaleString()} tracks</strong> ·{" "}
            {formatBytes(stats.bytes)} on disk
          </p>
          {stats.tracks > 0 && (
            <dl>
              <dt>File extensions</dt>
              <dd>
                {counts(stats.extensions, (name) => name.toUpperCase()) ||
                  "Unavailable"}
              </dd>
              <dt>Audio formats</dt>
              <dd>
                {counts(stats.formats, (name) => name.toUpperCase()) ||
                  "Unavailable"}
              </dd>
              <dt>Sample rates</dt>
              <dd>
                {counts(
                  stats.sample_rates,
                  (hz) => `${Number(hz) / 1000} kHz`,
                ) || "Unavailable"}
              </dd>
              <dt>Average audio bitrate</dt>
              <dd>
                {stats.bitrate_average_kbps === null
                  ? "Unavailable"
                  : `${Math.round(stats.bitrate_average_kbps)} kbps (${stats.bitrate_min_kbps}–${stats.bitrate_max_kbps} kbps)`}
              </dd>
            </dl>
          )}
          {stats.sampled > 0 && (
            <p className="dim small">
              Stream properties checked for {stats.sampled.toLocaleString()} of{" "}
              {stats.tracks.toLocaleString()} tracks.
              {stats.unreadable > 0 &&
                ` Could not read ${stats.unreadable} of those files.`}
            </p>
          )}
        </>
      )}
    </details>
  );
}
