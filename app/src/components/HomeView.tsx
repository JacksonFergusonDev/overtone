import { useMemo } from "react";
import { formatHours, plural } from "../lib/format";
import type { Vibe, VibeId } from "../lib/types";
import { vibeTree, vibeWithDescendants } from "../lib/vibes";
import { goTo } from "../store/actions";
import { useLibrary } from "../store/library";
import { useNeedsReviewCount } from "../store/selectors";
import { showVibe } from "../store/ui";

interface Branch {
  root: Vibe;
  nested: Vibe[];
  tracks: number;
  durationMs: number;
}

/** Each top-level vibe with the vibes below it, and what the branch adds up to. */
function useBranches(): Branch[] {
  const vibes = useLibrary((s) => s.vibes);
  const tracks = useLibrary((s) => s.tracks);
  return useMemo(() => {
    const branches: Branch[] = [];
    for (const { vibe, depth } of vibeTree(vibes)) {
      if (depth === 0)
        branches.push({ root: vibe, nested: [], tracks: 0, durationMs: 0 });
      else branches.at(-1)?.nested.push(vibe);
    }
    const branchOf = new Map<VibeId, Branch>();
    for (const branch of branches) {
      for (const id of vibeWithDescendants(vibes, branch.root.id))
        branchOf.set(id, branch);
    }
    for (const track of tracks.values()) {
      // A track in several vibes of one branch counts once.
      const found = new Set(track.vibes.map((id) => branchOf.get(id)));
      for (const branch of found) {
        if (!branch) continue;
        branch.tracks += 1;
        branch.durationMs += track.properties.duration_ms ?? 0;
      }
    }
    return branches;
  }, [vibes, tracks]);
}

function BranchCard({ root, nested, tracks, durationMs }: Branch) {
  return (
    <li className="card home-card">
      <button
        type="button"
        className="home-card-main"
        onClick={() => showVibe(root.id)}
      >
        <span className="home-card-title truncate" title={root.path}>
          {root.path}
        </span>
        <span className="dim small num">
          {plural(tracks, "track")}
          {durationMs > 0 && ` · ${formatHours(durationMs)}`}
        </span>
      </button>
      {nested.length > 0 && (
        <div className="chips">
          {nested.map((vibe) => (
            <button
              key={vibe.id}
              type="button"
              className="chip"
              title={vibe.path}
              onClick={() => showVibe(vibe.id)}
            >
              <span className="truncate">
                {vibe.path.slice(root.path.length + 1)}
              </span>
            </button>
          ))}
        </div>
      )}
    </li>
  );
}

/** The page Overtone opens to on a computer: your vibes, or how to start. */
export function HomeView() {
  const total = useLibrary((s) => s.order.length);
  const branches = useBranches();
  const reviewCount = useNeedsReviewCount();

  return (
    <div className="view scroll-view">
      <header className="view-header">
        <h1 className="view-title">Vibes</h1>
        {total > 0 && (
          <span className="view-count num">{plural(total, "track")}</span>
        )}
      </header>
      {total === 0 ? (
        <section className="card home-start">
          <h2>Add your music</h2>
          <p className="dim">
            Choose the folder that holds your music, then scan it. Overtone
            lists files where they are and never moves them.
          </p>
          <div className="card-actions">
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => goTo("settings")}
            >
              Open Settings
            </button>
          </div>
        </section>
      ) : (
        <>
          {reviewCount > 0 && (
            <p className="home-note dim">
              {plural(reviewCount, "flagged track")}{" "}
              {reviewCount === 1 ? "is" : "are"} waiting for you to listen.{" "}
              <button
                type="button"
                className="link-button"
                onClick={() => goTo("review")}
              >
                Review {reviewCount === 1 ? "it" : "them"}
              </button>
            </p>
          )}
          {branches.length > 0 ? (
            <ul className="home-grid" aria-label="Your vibes">
              {branches.map((branch) => (
                <BranchCard key={branch.root.id} {...branch} />
              ))}
            </ul>
          ) : (
            <section className="card home-start">
              <h2>Make your first vibe</h2>
              <p className="dim">
                Select tracks in All Tracks and press T to tag them. If your
                music is already sorted into folders, Import Collection turns
                the folders into vibes.
              </p>
              <div className="card-actions">
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={() => goTo("library")}
                >
                  Open All Tracks
                </button>
                <button
                  type="button"
                  className="btn"
                  onClick={() => goTo("collection")}
                >
                  Import Collection
                </button>
              </div>
            </section>
          )}
        </>
      )}
    </div>
  );
}
