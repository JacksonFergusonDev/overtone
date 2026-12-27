import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { HealthFinding } from "../bindings/HealthFinding";
import type { LibraryHealthReport } from "../bindings/LibraryHealthReport";
import { backend, errorMessage } from "../lib/backend";
import { goTo } from "../store/actions";
import { openTrackInspect, showVibe, useUi } from "../store/ui";

const label = (value: string) => value.charAt(0).toUpperCase() + value.slice(1);

function workflowLabel(finding: HealthFinding) {
  switch (finding.action) {
    case "duplicates":
      return "Find duplicates";
    case "files":
    case "analysis":
      return "Open Settings";
    case "sync":
      return "Open Sync";
    case "vibes":
      return finding.vibe_id === null ? "Inspect track" : "Open vibe";
    default:
      return "Inspect track";
  }
}

function openFinding(finding: HealthFinding) {
  if (finding.action === "duplicates") {
    goTo("duplicates");
  } else if (finding.action === "files" || finding.action === "analysis") {
    goTo("settings");
  } else if (finding.action === "sync") {
    goTo("sync");
  } else if (finding.action === "vibes" && finding.vibe_id !== null) {
    showVibe(finding.vibe_id);
  } else if (finding.track_id !== null) {
    openTrackInspect(finding.track_id);
  } else {
    goTo(finding.action === "quality" ? "review" : "library");
  }
}

export function HealthView() {
  const active = useUi((state) => state.view === "health");
  const [report, setReport] = useState<LibraryHealthReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [category, setCategory] = useState("all");
  const [severity, setSeverity] = useState("all");
  const [status, setStatus] = useState("open");
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const initialRequest = useRef<Promise<LibraryHealthReport> | null>(null);
  const initialLoading = !report && !error && !busy;

  const load = useCallback(async (refresh: boolean) => {
    setBusy(true);
    setError(null);
    try {
      setReport(await backend.libraryHealth(refresh));
      setSelected(new Set());
      setPage(0);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    if (!active || !initialLoading) return;
    let ignore = false;
    initialRequest.current ??= backend.libraryHealth(false);
    void initialRequest.current.then(
      (result) => {
        if (!ignore) setReport(result);
      },
      (err: unknown) => {
        if (!ignore) setError(errorMessage(err));
      },
    );
    return () => {
      ignore = true;
    };
  }, [active, initialLoading]);

  const visible = useMemo(
    () =>
      (report?.findings ?? []).filter(
        (finding) =>
          (category === "all" || finding.category === category) &&
          (severity === "all" || finding.severity === severity) &&
          (status === "all" ||
            finding.dismissed === (status === "dismissed")) &&
          `${finding.title} ${finding.subject} ${finding.detail} ${finding.path ?? ""}`
            .toLowerCase()
            .includes(query.trim().toLowerCase()),
      ),
    [report, category, severity, status, query],
  );
  const pageCount = Math.max(1, Math.ceil(visible.length / 50));
  const pageFindings = visible.slice(page * 50, page * 50 + 50);
  const selectedVisible = pageFindings.filter((finding) =>
    selected.has(finding.id),
  );
  const update = async (dismissed: boolean) => {
    const ids = selectedVisible
      .filter((finding) => finding.dismissed !== dismissed)
      .map((finding) => finding.id);
    if (!ids.length) return;
    setBusy(true);
    setError(null);
    try {
      await backend.reviewLibraryHealth(ids, dismissed);
      setReport(await backend.libraryHealth(false));
      setSelected(new Set());
      setPage(0);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };
  const changeFilter = (set: (value: string) => void, value: string) => {
    set(value);
    setSelected(new Set());
    setPage(0);
  };

  return (
    <div className="view scroll-view health-view">
      <header className="view-header">
        <h1 className="view-title">Library health</h1>
        <button
          className="btn"
          disabled={busy || initialLoading}
          onClick={() => void load(true)}
        >
          {busy || initialLoading ? "Checking…" : "Refresh health"}
        </button>
      </header>
      {error && (
        <p className="error-text" role="alert">
          Couldn't load or update library health: {error}
        </p>
      )}
      {!report && !error && (
        <p role="status" className="dim">
          Loading library health…
        </p>
      )}
      {report && (
        <>
          <p className="dim small">
            Last checked {new Date(report.captured_at).toLocaleString()}
          </p>
          <section className="card health-summary" aria-label="Health summary">
            <div>
              <strong>
                {report.findings
                  .filter((finding) => !finding.dismissed)
                  .length.toLocaleString()}
              </strong>
              <span>Open findings</span>
            </div>
            <div>
              <strong>
                {report.findings
                  .filter((finding) => finding.dismissed)
                  .length.toLocaleString()}
              </strong>
              <span>Dismissed</span>
            </div>
            <div>
              <strong>
                {report.findings
                  .filter(
                    (finding) =>
                      !finding.dismissed && finding.severity === "error",
                  )
                  .length.toLocaleString()}
              </strong>
              <span>Errors</span>
            </div>
          </section>
          <section className="card health-findings" aria-label="Findings">
            <div className="card-header">
              <h2>Findings</h2>
              <span className="dim">
                {visible.length.toLocaleString()} shown
              </span>
            </div>
            <div className="health-filters">
              <label>
                Search{" "}
                <input
                  value={query}
                  onChange={(event) =>
                    changeFilter(setQuery, event.target.value)
                  }
                  placeholder="Search findings"
                />
              </label>
              <label>
                Category{" "}
                <select
                  value={category}
                  onChange={(event) =>
                    changeFilter(setCategory, event.target.value)
                  }
                >
                  <option value="all">All categories</option>
                  {[
                    "audio",
                    "metadata",
                    "files",
                    "compatibility",
                    "organization",
                    "artwork",
                    "analysis",
                  ].map((value) => (
                    <option key={value} value={value}>
                      {label(value)}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Severity{" "}
                <select
                  value={severity}
                  onChange={(event) =>
                    changeFilter(setSeverity, event.target.value)
                  }
                >
                  <option value="all">All severities</option>
                  {["error", "warning", "notice"].map((value) => (
                    <option key={value} value={value}>
                      {label(value)}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Status{" "}
                <select
                  value={status}
                  onChange={(event) =>
                    changeFilter(setStatus, event.target.value)
                  }
                >
                  <option value="open">Open</option>
                  <option value="dismissed">Dismissed</option>
                  <option value="all">All</option>
                </select>
              </label>
            </div>
            <div className="card-actions">
              <label className="checkbox">
                <input
                  type="checkbox"
                  checked={
                    pageFindings.length > 0 &&
                    selectedVisible.length === pageFindings.length
                  }
                  onChange={(event) =>
                    setSelected(
                      event.target.checked
                        ? new Set(pageFindings.map((finding) => finding.id))
                        : new Set(),
                    )
                  }
                />{" "}
                Select shown
              </label>
              <span className="dim small">
                {selectedVisible.length} selected
              </span>
              <button
                className="btn"
                disabled={
                  busy || !selectedVisible.some((finding) => !finding.dismissed)
                }
                onClick={() => void update(true)}
              >
                Dismiss selected
              </button>
              <button
                className="btn"
                disabled={
                  busy || !selectedVisible.some((finding) => finding.dismissed)
                }
                onClick={() => void update(false)}
              >
                Restore selected
              </button>
            </div>
            {visible.length === 0 ? (
              <p className="empty">No findings match these filters.</p>
            ) : (
              <ul className="health-list">
                {pageFindings.map((finding) => (
                  <li key={finding.id}>
                    <label className="health-select">
                      <input
                        type="checkbox"
                        aria-label={`Select ${finding.title}: ${finding.subject}`}
                        checked={selected.has(finding.id)}
                        onChange={(event) =>
                          setSelected((current) => {
                            const next = new Set(current);
                            if (event.target.checked) next.add(finding.id);
                            else next.delete(finding.id);
                            return next;
                          })
                        }
                      />
                    </label>
                    <div className="health-finding">
                      <div>
                        <strong>{finding.title}</strong>{" "}
                        <span className="dim small">
                          {label(finding.category)} · {label(finding.severity)}
                          {finding.dismissed ? " · Dismissed" : ""}
                        </span>
                      </div>
                      <p>{finding.subject}</p>
                      <p className="dim small">{finding.detail}</p>
                      {finding.path && (
                        <p className="dim small">{finding.path}</p>
                      )}
                    </div>
                    <div className="health-row-actions">
                      <button
                        className="btn"
                        onClick={() => openFinding(finding)}
                      >
                        {workflowLabel(finding)}
                      </button>
                      {finding.action === "sync" &&
                        finding.track_id !== null && (
                          <button
                            className="btn"
                            onClick={() => {
                              if (finding.track_id !== null)
                                openTrackInspect(finding.track_id);
                            }}
                          >
                            Inspect track
                          </button>
                        )}
                    </div>
                  </li>
                ))}
              </ul>
            )}
            {pageCount > 1 && (
              <div className="card-actions">
                <button
                  className="btn"
                  disabled={page === 0}
                  onClick={() => {
                    setPage(page - 1);
                    setSelected(new Set());
                  }}
                >
                  Previous
                </button>
                <span className="dim">
                  Page {page + 1} of {pageCount}
                </span>
                <button
                  className="btn"
                  disabled={page + 1 >= pageCount}
                  onClick={() => {
                    setPage(page + 1);
                    setSelected(new Set());
                  }}
                >
                  Next
                </button>
              </div>
            )}
          </section>
          <section className="card health-history" aria-label="Health history">
            <h2>History</h2>
            <p className="dim small">
              Refreshing records a snapshot of open and dismissed findings.{" "}
              {category === "all" ? "All categories" : label(category)} shown.
            </p>
            {report.snapshots.length === 0 ? (
              <p className="dim">No snapshots yet.</p>
            ) : (
              <ul>
                {report.snapshots.map((snapshot, index) => (
                  <li key={`${snapshot.captured_at}-${index}`}>
                    <time>
                      {new Date(snapshot.captured_at).toLocaleString()}
                    </time>
                    <span>
                      {snapshot.counts
                        .filter(
                          (count) =>
                            category === "all" || count.category === category,
                        )
                        .reduce((sum, count) => sum + count.open, 0)
                        .toLocaleString()}{" "}
                      open ·{" "}
                      {snapshot.counts
                        .filter(
                          (count) =>
                            category === "all" || count.category === category,
                        )
                        .reduce((sum, count) => sum + count.dismissed, 0)
                        .toLocaleString()}{" "}
                      dismissed
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </>
      )}
    </div>
  );
}
