import {
  ArrowLeft,
  AudioLines,
  Bookmark,
  Headphones,
  Pause,
  Play,
  RotateCcw,
  RotateCw,
  Search,
  SkipBack,
  SkipForward,
} from "lucide-react";
import { useEffect, useState } from "react";
import type { DjSet } from "../bindings/DjSet";
import type { SetAnalysis } from "../bindings/SetAnalysis";
import { backend, imageSrc } from "../lib/backend";
import { formatClock } from "../lib/format";
import { isAndroid } from "../lib/platform";
import {
  descriptionWithoutSource,
  encodingTier,
  trackSearches,
  webUrl,
} from "../lib/setMetadata";
import { SetDescription, SetWebLink } from "./SetWebLink";
import { identifySong, useIdentify } from "../store/identify";
import { dropDraft, setDraft, useDraft } from "../store/drafts";
import {
  playingSet,
  playSet,
  playbackClock,
  seek,
  togglePlay,
  usePlayer,
} from "../store/player";
import {
  chaptersOf,
  notesFor,
  parseSetTracklist,
  requestSetAnalysis,
  selectSet,
  setGenreOptions,
  updateSetNotes,
  useSets,
  type RecordingSource,
} from "../store/sets";
import { useUi } from "../store/ui";
import { IdentifiedSongs } from "./IdentifiedSongs";
import { SetWaveform } from "./SetWaveform";

const NO_PEAKS: [number, number][] = [];
const MINUTE = 60;

function RecordingQuality({
  set,
  report,
}: {
  set: DjSet;
  report: SetAnalysis | "loading" | string | undefined;
}) {
  const source = useSets((state) => state.notes.get(set.path)?.source) ?? "";
  const metrics = typeof report === "object" ? report : undefined;
  const findings = metrics
    ? [
        metrics.stereo === "mono" && "Mono recording",
        metrics.stereo === "near_mono" && "Nearly mono despite two channels",
        metrics.stereo === "narrow" && "Narrow stereo image",
        metrics.stereo === "stereo" && "Stereo separation detected",
        metrics.full_scale_percent >= 0.1 && "Frequent full-scale peaks",
        metrics.skipped_packets > 0 && "Unreadable audio packets",
      ].filter(Boolean)
    : [];
  return (
    <section className="sets-section" aria-labelledby="set-quality">
      <h3 id="set-quality">Recording quality</h3>
      <label className="sets-source">
        Recording source
        <select
          value={source}
          onChange={(event) =>
            updateSetNotes(set.path, {
              source: event.target.value as RecordingSource,
            })
          }
        >
          <option value="">Unknown</option>
          <option>Soundboard</option>
          <option>Room mic</option>
          <option>Mixed feed</option>
        </select>
      </label>
      {report === "loading" && (
        <p role="status" className="dim">
          Preparing recording measurements…
        </p>
      )}
      {typeof report === "string" && report !== "loading" && (
        <>
          <p className="error-text" role="alert">
            {report}
          </p>
          <button
            type="button"
            className="btn"
            onClick={() => requestSetAnalysis(set)}
          >
            Retry analysis
          </button>
        </>
      )}
      {metrics && (
        <>
          <p>
            {findings.length
              ? findings.join(" · ")
              : "No strong signal warnings detected."}
          </p>
          <dl className="sets-metadata">
            <dt>Samples at full scale</dt>
            <dd>{metrics.full_scale_percent.toFixed(3)}%</dd>
            <dt>Low-frequency energy</dt>
            <dd>{metrics.bass_percent.toFixed(1)}%</dd>
            {metrics.stereo_difference_db !== null && (
              <>
                <dt>Stereo difference</dt>
                <dd>{metrics.stereo_difference_db.toFixed(1)} dB</dd>
              </>
            )}
            <dt>Skipped audio packets</dt>
            <dd>{metrics.skipped_packets}</dd>
          </dl>
        </>
      )}
      <p className="dim small">
        Use the measurements and your ears to label the recording source. Mix
        choices and the venue can affect these measurements.
      </p>
    </section>
  );
}

function SetGenre({ path }: { path: string }) {
  const notes = useSets((state) => state.notes);
  const current = notes.get(path)?.genre ?? "";
  const draft = `set:${path}:genre`;
  const value = useDraft(draft) ?? current;
  const options = setGenreOptions(notes);
  return (
    <form
      className="sets-bookmark"
      onSubmit={(event) => {
        event.preventDefault();
        const label = value.trim();
        const genre =
          options.find(
            (option) =>
              option.toLocaleLowerCase() === label.toLocaleLowerCase(),
          ) ?? label;
        updateSetNotes(path, { genre });
        dropDraft(draft);
      }}
    >
      <label htmlFor="set-genre">Genre</label>
      <input
        id="set-genre"
        list="set-genres"
        value={value}
        onChange={(event) => setDraft(draft, event.target.value)}
      />
      <datalist id="set-genres">
        {options.map((option) => (
          <option key={option} value={option} />
        ))}
      </datalist>
      <button
        type="submit"
        className="btn btn-small"
        disabled={value.trim() === current}
      >
        Save genre
      </button>
    </form>
  );
}

export function SetDetail({ set, phone }: { set: DjSet; phone: boolean }) {
  const report = useSets((state) => state.analyses.get(set.path));
  const notes =
    useSets((state) => state.notes.get(set.path)) ?? notesFor(set.path);
  const active = usePlayer((state) => {
    const currentSet = playingSet(state);
    return (
      currentSet?.path === set.path && currentSet.revision === set.revision
    );
  });
  const playing = usePlayer((state) => active && state.playing);
  const playbackError = usePlayer((state) => (active ? state.error : null));
  const playbackPosition = usePlayer((state) => (active ? state.position : 0));
  const playbackDuration = usePlayer((state) => (active ? state.duration : 0));
  const [preview, setPreview] = useState<{
    revision: string;
    waveform: [number, number][];
  }>();
  const [artwork, setArtwork] = useState<string | null>(null);
  const [zoom, setZoom] = useState(false);
  const visible = useUi((state) => state.view === "sets");
  const identifying = useIdentify((state) => state.running);
  const identified = useIdentify((state) => state.results.get(set.path));
  const tracklistDraft = `set:${set.path}:tracklist`;
  const tracklist = useDraft(tracklistDraft);
  const [tracklistError, setTracklistError] = useState(false);
  const [openLookups, setOpenLookups] = useState<ReadonlySet<number>>(
    new Set(),
  );

  const bitrate = set.properties.bitrate_kbps;
  const tier = encodingTier(set.properties);
  const sourceUrl = set.source_url ? webUrl(set.source_url) : undefined;
  const description = descriptionWithoutSource(
    set.description || set.tags.comment || "",
    sourceUrl,
  );
  const analysis = typeof report === "object" ? report : undefined;
  const previewWaveform =
    preview?.revision === set.revision ? preview.waveform : undefined;
  const duration =
    playbackDuration ||
    analysis?.duration_sec ||
    (set.properties.duration_ms ?? 0) / 1000;
  const position = Math.min(
    duration || Infinity,
    active ? playbackPosition : notes.position,
  );
  const chapters = chaptersOf(set, notes);
  const nextChapter = chapters.findIndex(
    (chapter) => chapter.start_sec > position + 0.001,
  );
  const chapterIndex = (nextChapter === -1 ? chapters.length : nextChapter) - 1;
  const chapter = chapters[chapterIndex];

  useEffect(() => {
    requestSetAnalysis(set);
    let current = true;
    void backend
      .setArtwork(set.path)
      .then((path) => {
        if (current) setArtwork(path);
      })
      .catch(() => {});
    return () => {
      current = false;
    };
  }, [set]);

  useEffect(() => {
    if (!isAndroid() || analysis) return;
    let current = true;
    void backend
      .setWaveformPreview(set.path)
      .then((waveform) => {
        if (current && waveform?.length)
          setPreview({ revision: set.revision, waveform });
      })
      .catch(() => {
        // The full analysis still runs if sampling is unavailable.
      });
    return () => {
      current = false;
    };
  }, [analysis, set.path, set.revision]);

  const jump = (time: number) => {
    const target = Math.max(0, Math.min(duration || Infinity, time));
    if (active) seek(target);
    else playSet(set, target);
  };

  const bookmark = () => {
    const seconds = active ? playbackClock().position : position;
    updateSetNotes(set.path, {
      bookmarks: [
        ...notes.bookmarks,
        { id: crypto.randomUUID(), title: "", seconds },
      ].sort((a, b) => a.seconds - b.seconds),
    });
  };

  return (
    <article className="sets-detail" aria-label="Set details">
      {phone && (
        <button
          type="button"
          className="btn btn-small sets-back"
          onClick={() => selectSet(null)}
        >
          <ArrowLeft size={16} aria-hidden="true" /> All sets
        </button>
      )}
      <header className="sets-recording">
        {artwork ? (
          <img className="sets-cover" src={imageSrc(artwork)} alt="" />
        ) : (
          <div className="sets-cover sets-cover-placeholder">
            <Headphones size={28} aria-hidden="true" />
          </div>
        )}
        <div className="sets-recording-copy">
          <h2>{set.title}</h2>
          {set.tags.artist && <p className="dim">{set.tags.artist}</p>}
          <p className="dim small">
            {set.properties.format?.toUpperCase() ?? "Audio"}
            {bitrate ? ` · ${bitrate} kbps` : ""}
            {duration > 0 ? ` · ${formatClock(duration)}` : ""}
          </p>
        </div>
      </header>

      <section className="sets-section sets-transport" aria-label="Set player">
        <SetWaveform
          buckets={analysis?.waveform ?? previewWaveform ?? NO_PEAKS}
          chapters={chapters}
          position={position}
          duration={duration}
          zoomSpan={zoom && duration > MINUTE ? MINUTE : undefined}
          followPlayback={playing && visible}
          onSeek={jump}
        />
        {report === "loading" && (
          <p className="dim small" role="status">
            {previewWaveform
              ? "Showing waveform preview…"
              : "Preparing waveform…"}
          </p>
        )}
        <div className="sets-clock num">
          <span>{formatClock(position)}</span>
          <span>
            {duration > 0
              ? `−${formatClock(Math.max(0, duration - position))}`
              : "0:00"}
          </span>
        </div>
        <div className="sets-controls sets-transport-controls">
          <div className="sets-transport-row">
            <button
              type="button"
              className="btn"
              aria-label="Back 15 seconds"
              onClick={() => jump(position - 15)}
            >
              <RotateCcw size={16} aria-hidden="true" /> 15s
            </button>
            <button
              type="button"
              className="btn primary"
              onClick={() => (active ? togglePlay() : playSet(set))}
            >
              {playing ? (
                <Pause size={16} aria-hidden="true" />
              ) : (
                <Play size={16} aria-hidden="true" />
              )}
              {playing ? "Pause set" : position > 0 ? "Resume set" : "Play set"}
            </button>
            <button
              type="button"
              className="btn"
              aria-label="Forward 30 seconds"
              onClick={() => jump(position + 30)}
            >
              30s <RotateCw size={16} aria-hidden="true" />
            </button>
          </div>
          <div className="sets-transport-row">
            {duration > MINUTE && (
              <button
                type="button"
                className="btn"
                aria-pressed={zoom}
                onClick={() => setZoom(!zoom)}
              >
                {zoom ? "Show whole set" : "Zoom around playhead"}
              </button>
            )}
            <button type="button" className="btn" onClick={bookmark}>
              <Bookmark size={16} aria-hidden="true" /> Add bookmark
            </button>
          </div>
          <div className="sets-transport-row">
            <button
              type="button"
              className="btn"
              disabled={identifying !== null}
              onClick={() =>
                void identifySong(
                  set,
                  active ? playbackClock().position : position,
                )
              }
            >
              <AudioLines size={16} aria-hidden="true" />
              {identifying === set.path ? "Identifying…" : "Identify song"}
            </button>
          </div>
        </div>
        {chapter && (
          <p className="sets-current-chapter">
            <span className="num">{formatClock(chapter.start_sec)}</span>{" "}
            {chapter.title || `Chapter ${chapterIndex + 1}`}
          </p>
        )}
        <p
          className={identified?.failed ? "error-text" : undefined}
          role="status"
        >
          {identifying === set.path ? "" : identified?.text}
        </p>
        {playbackError && (
          <p className="error-text" role="alert">
            {playbackError}
          </p>
        )}
      </section>

      <section className="sets-section" aria-labelledby="set-tracklist">
        <header className="sets-section-header">
          <h3 id="set-tracklist">Tracklist</h3>
          {set.chapters_from_cue && !notes.tracklist.length && (
            <span className="dim small">Cue sheet</span>
          )}
          {chapters.length > 0 && (
            <div className="sets-chapter-buttons">
              <button
                type="button"
                className="icon-button"
                aria-label="Previous chapter"
                disabled={chapterIndex < 0}
                onClick={() =>
                  jump(chapters[Math.max(0, chapterIndex - 1)].start_sec)
                }
              >
                <SkipBack size={16} aria-hidden="true" />
              </button>
              <button
                type="button"
                className="icon-button"
                aria-label="Next chapter"
                disabled={chapterIndex >= chapters.length - 1}
                onClick={() => jump(chapters[chapterIndex + 1].start_sec)}
              >
                <SkipForward size={16} aria-hidden="true" />
              </button>
            </div>
          )}
        </header>
        {chapters.length > 0 ? (
          <ol className="sets-chapters">
            {chapters.map((entry, index) => (
              <li key={entry.start_sec}>
                <button
                  type="button"
                  className="sets-jump"
                  aria-current={index === chapterIndex ? "true" : undefined}
                  onClick={() => jump(entry.start_sec)}
                  onDoubleClick={() => {
                    if (active && !playing) togglePlay();
                  }}
                >
                  <span className="num">{formatClock(entry.start_sec)}</span>{" "}
                  <span>{entry.title || `Chapter ${index + 1}`}</span>
                </button>
                {entry.title.trim() && (
                  <button
                    type="button"
                    className="icon-button sets-lookup-button"
                    aria-label={`Look up ${entry.title}`}
                    aria-expanded={openLookups.has(entry.start_sec)}
                    aria-controls={
                      openLookups.has(entry.start_sec)
                        ? `set-lookup-${index}`
                        : undefined
                    }
                    onClick={() =>
                      setOpenLookups((previous) => {
                        const next = new Set(previous);
                        if (next.has(entry.start_sec))
                          next.delete(entry.start_sec);
                        else next.add(entry.start_sec);
                        return next;
                      })
                    }
                  >
                    <Search size={16} aria-hidden="true" />
                  </button>
                )}
                {openLookups.has(entry.start_sec) && (
                  <div className="sets-lookup" id={`set-lookup-${index}`}>
                    {trackSearches(entry.title).map(
                      ([service, url, preferApp]) => (
                        <SetWebLink
                          key={service}
                          href={url}
                          preferApp={preferApp}
                        >
                          {service}
                        </SetWebLink>
                      ),
                    )}
                  </div>
                )}
              </li>
            ))}
          </ol>
        ) : (
          <p className="dim">This file has no embedded chapters.</p>
        )}
        {tracklist !== undefined ? (
          <form
            className="sets-tracklist-form"
            onSubmit={(event) => {
              event.preventDefault();
              const parsed = parseSetTracklist(tracklist, duration);
              if (!parsed.length) {
                setTracklistError(true);
                return;
              }
              updateSetNotes(set.path, { tracklist: parsed });
              dropDraft(tracklistDraft);
            }}
          >
            <label htmlFor="set-tracklist-input">
              One entry per line, such as 12:40 Artist – Title
            </label>
            <textarea
              id="set-tracklist-input"
              rows={5}
              value={tracklist}
              onChange={(event) => {
                setDraft(tracklistDraft, event.target.value);
                setTracklistError(false);
              }}
            />
            {tracklistError && (
              <p role="alert" className="error-text">
                Add at least one timestamp and title within the set.
              </p>
            )}
            <div className="sets-controls">
              <button type="submit" className="btn primary">
                Save tracklist
              </button>
              <button
                type="button"
                className="btn"
                onClick={() => dropDraft(tracklistDraft)}
              >
                Cancel
              </button>
            </div>
          </form>
        ) : (
          <div className="sets-controls">
            <button
              type="button"
              className="btn btn-small"
              onClick={() => {
                setDraft(
                  tracklistDraft,
                  notes.tracklist
                    .map(
                      (entry) =>
                        `${formatClock(entry.start_sec)} ${entry.title}`,
                    )
                    .join("\n"),
                );
                setTracklistError(false);
              }}
            >
              {notes.tracklist.length ? "Edit tracklist" : "Paste tracklist"}
            </button>
            {notes.tracklist.length > 0 && (
              <button
                type="button"
                className="btn btn-small"
                onClick={() => updateSetNotes(set.path, { tracklist: [] })}
              >
                {set.chapters_from_cue
                  ? "Use cue sheet"
                  : "Remove pasted tracklist"}
              </button>
            )}
          </div>
        )}
      </section>

      <IdentifiedSongs path={set.path} songs={notes.identified} onJump={jump} />

      <section className="sets-section" aria-labelledby="set-bookmarks">
        <h3 id="set-bookmarks">Bookmarks</h3>
        {notes.bookmarks.length === 0 && (
          <p className="dim">Save a moment to come back to it later.</p>
        )}
        {notes.bookmarks.map((item) => (
          <div className="sets-bookmark" key={item.id}>
            <button
              type="button"
              className="btn btn-small num"
              aria-label={`Go to bookmark at ${formatClock(item.seconds)}`}
              onClick={() => jump(item.seconds)}
            >
              {formatClock(item.seconds)}
            </button>
            <input
              aria-label={`Bookmark name at ${formatClock(item.seconds)}`}
              placeholder="Name this moment"
              value={item.title}
              onChange={(event) =>
                updateSetNotes(set.path, {
                  bookmarks: notes.bookmarks.map((saved) =>
                    saved.id === item.id
                      ? { ...saved, title: event.target.value }
                      : saved,
                  ),
                })
              }
            />
            <button
              type="button"
              className="btn btn-small"
              onClick={() =>
                updateSetNotes(set.path, {
                  bookmarks: notes.bookmarks.filter(
                    (saved) => saved.id !== item.id,
                  ),
                })
              }
            >
              Remove
            </button>
          </div>
        ))}
      </section>

      <div className="card sets-info">
        <RecordingQuality set={set} report={report} />
        <SetGenre path={set.path} />
        <dl className="sets-metadata">
          {set.tags.album && (
            <>
              <dt>Album</dt>
              <dd>{set.tags.album}</dd>
            </>
          )}
          {set.tags.release_date && (
            <>
              <dt>Date</dt>
              <dd>{set.tags.release_date}</dd>
            </>
          )}
          {set.properties.sample_rate_hz && (
            <>
              <dt>Sample rate</dt>
              <dd>{set.properties.sample_rate_hz.toLocaleString()} Hz</dd>
            </>
          )}
          {bitrate !== null && (
            <>
              <dt>Bitrate</dt>
              <dd>
                {bitrate} kbps
                {tier && (
                  <span
                    className="sets-encoding"
                    title="Encoding bitrate for this codec and channel count"
                  >
                    {tier}
                  </span>
                )}
              </dd>
            </>
          )}
          {set.source_url && (
            <>
              <dt>Source</dt>
              <dd>
                {sourceUrl ? (
                  <SetWebLink href={sourceUrl}>{set.source_url}</SetWebLink>
                ) : (
                  set.source_url
                )}
              </dd>
            </>
          )}
          <dt>File</dt>
          <dd>{set.relative_path}</dd>
        </dl>
        {description && <SetDescription text={description} />}
      </div>
    </article>
  );
}
