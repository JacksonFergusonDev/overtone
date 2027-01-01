import { act, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { HistoryQuery } from "../bindings/HistoryQuery";
import { backend, resetBackend } from "../test/backendMock";
import { TRACKS, VIBES } from "../test/fixtures";
import { DEFAULT_RULES } from "../lib/playHistory";
import {
  historyChanged,
  preloadHistory,
  resetHistory,
  useHistory,
} from "../store/history";
import { emptyHistory, historyOf } from "../test/playHistory";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));
const save = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save }));

let history: ReturnType<typeof historyOf>;

function serve() {
  history = historyOf(() => ({ tracks: TRACKS, vibes: VIBES }));
  backend.playHistoryReconciliation.mockImplementation(async (query) =>
    history.reconciliation(query),
  );
  backend.decidePlayHistoryMatch.mockImplementation(
    async (entryId, trackId, decision) =>
      history.decide(entryId, trackId, decision),
  );
  backend.playHistoryReport.mockImplementation(async (q: HistoryQuery) =>
    history.report(q),
  );
  backend.playHistoryTrack.mockImplementation(
    async (q: HistoryQuery, key: string) => history.track(q, key),
  );
  backend.playHistorySet.mockImplementation(
    async (q: HistoryQuery, id: number) => history.set(q, id),
  );
  backend.playHistoryLog.mockImplementation(async (q: HistoryQuery) =>
    history.log(q),
  );
  backend.comparePlayHistory.mockImplementation(
    async (a: HistoryQuery, b: HistoryQuery) => history.compare(a, b),
  );
  backend.labelPlayHistorySet.mockImplementation(async (_q, id, label) =>
    history.label(id, label),
  );
  backend.importPlayHistory.mockImplementation(async (refresh: boolean) =>
    history.import(refresh),
  );
}

async function openPage() {
  const app = await renderApp();
  await app.user.click(screen.getByRole("button", { name: "History" }));
  return app;
}

beforeEach(() => {
  resetBackend();
  localStorage.clear();
  resetStores();
  save.mockReset();
});

it("asks before the first import and never reads Serato by itself", async () => {
  const { user } = await openPage();
  const button = await screen.findByRole("button", {
    name: "Import from Serato",
  });
  expect(screen.getByText(/never changes them/)).toBeInTheDocument();
  expect(backend.importPlayHistory).not.toHaveBeenCalled();

  serve();
  await user.click(button);
  expect(backend.importPlayHistory).toHaveBeenCalledExactlyOnceWith(false);
  expect(
    await screen.findByText(/^You've played .* different tracks in .* sets\.$/),
  ).toBeInTheDocument();
});

it("says when there is nothing to import, and when reading failed", async () => {
  const { user } = await openPage();
  const button = await screen.findByRole("button", {
    name: "Import from Serato",
  });
  await user.click(button);
  expect(
    await screen.findByText(/didn't find any Serato play history/),
  ).toBeInTheDocument();
  backend.importPlayHistory.mockResolvedValue({
    sources: [
      { path: "/x", status: "failed", sessions: 0, message: "Damaged." },
    ],
    sessions_added: 0,
    entries_added: 0,
    entries_updated: 0,
  });
  await user.click(button);
  expect(
    await screen.findByText("Couldn't read /x: Damaged."),
  ).toBeInTheDocument();
});

it("shows an error from the library instead of an empty page", async () => {
  backend.playHistoryReport.mockRejectedValue({
    code: "library",
    message: "The library is damaged.",
  });
  await openPage();
  expect(await screen.findByText(/library is damaged/)).toBeInTheDocument();
});

it("keeps the Overview to its few parts", async () => {
  serve();
  const { container } = await openPage();
  await screen.findByRole("heading", { name: "Your most played" });
  const view = container.querySelector(".history-overview") as HTMLElement;
  const headings = within(view)
    .getAllByRole("heading")
    .map((h) => h.textContent?.trim());
  expect(headings.length).toBeLessThanOrEqual(4);
  expect(headings.slice(0, 3)).toEqual([
    "Plays by month",
    "Your most played",
    "Your latest sets",
  ]);
  expect(within(view).getAllByRole("term")).toHaveLength(4);
  // It was imported from before, so it looks for new sessions by itself.
  await waitFor(() =>
    expect(backend.importPlayHistory).toHaveBeenCalledWith(true),
  );
});

it("sends the same filter with every request", async () => {
  serve();
  const { user } = await openPage();
  await screen.findByRole("heading", { name: "Your most played" });
  await user.selectOptions(
    screen.getByRole("combobox", { name: "Sets to count" }),
    "gig",
  );
  await user.click(screen.getByRole("tab", { name: "Explore" }));
  await waitFor(() =>
    expect(backend.playHistoryReport.mock.lastCall?.[0].sets).toBe("gig"),
  );
  const grid = await screen.findByRole("grid", { name: "Played tracks" });
  await user.click(within(grid).getAllByRole("row")[1]);
  await screen.findByRole("complementary", { name: "Track history" });
  await waitFor(() =>
    expect(backend.playHistoryTrack.mock.lastCall?.[0].sets).toBe("gig"),
  );
  await user.click(screen.getByRole("tab", { name: "Data" }));
  await user.click(screen.getByRole("tab", { name: "Log" }));
  await screen.findByRole("grid", { name: "Every load" });
  expect(backend.playHistoryLog.mock.lastCall?.[0].sets).toBe("gig");
});

it("labels a set, and ignoring it takes it out of the list", async () => {
  serve();
  const { user } = await openPage();
  await screen.findByRole("heading", { name: "Your most played" });
  await user.click(screen.getByRole("tab", { name: "Explore" }));
  await user.click(screen.getByRole("tab", { name: "Sets" }));
  const count = async () =>
    Number(
      (await screen.findByRole("grid", { name: "Sets" })).getAttribute(
        "aria-rowcount",
      ),
    );
  const before = await count();
  await user.click(
    within(screen.getByRole("grid", { name: "Sets" })).getAllByRole("row")[1],
  );
  await user.click(await screen.findByRole("button", { name: "Ignored" }));
  await waitFor(async () => expect(await count()).toBe(before - 1));
});

it("changes a rule on the Data level only when it is a number", async () => {
  serve();
  const { user } = await openPage();
  await screen.findByRole("heading", { name: "Your most played" });
  await user.click(screen.getByRole("tab", { name: "Data" }));
  await user.click(screen.getByRole("tab", { name: "Rules and export" }));
  const field = screen.getByRole("spinbutton", { name: /A play is at least/ });
  await user.clear(field);
  await user.tab();
  expect(field).toHaveValue(60);
  await user.clear(field);
  await user.type(field, "120{Enter}");
  await waitFor(() =>
    expect(backend.playHistoryReport.mock.lastCall?.[0].rules.min_seconds).toBe(
      120,
    ),
  );
  await user.click(await screen.findByRole("button", { name: "Reset" }));
  await waitFor(() => expect(field).toHaveValue(60));
});

it("exports what the page shows, and nothing when cancelled", async () => {
  serve();
  const { user } = await openPage();
  await screen.findByRole("heading", { name: "Your most played" });
  await user.click(screen.getByRole("tab", { name: "Data" }));
  await user.click(screen.getByRole("tab", { name: "Rules and export" }));
  const button = screen.getByRole("button", { name: /Export as CSV/ });
  save.mockResolvedValue(null);
  await user.click(button);
  expect(backend.exportPlayHistory).not.toHaveBeenCalled();
  save.mockResolvedValue("/tmp/plays.csv");
  await user.click(button);
  await waitFor(() =>
    expect(backend.exportPlayHistory).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ sets: "all" }),
      "plays",
      "/tmp/plays.csv",
    ),
  );
});

it("draws every Data tab, with a chart that arrow keys can read", async () => {
  serve();
  const { user } = await openPage();
  await screen.findByRole("heading", { name: "Your most played" });
  await user.click(screen.getByRole("tab", { name: "Data" }));
  for (const [tab, heading] of [
    ["Played and owned", "BPM"],
    ["Compare", "Tracks in both"],
    ["Mixing", "Pace"],
  ]) {
    await user.click(screen.getByRole("tab", { name: tab }));
    expect(
      await screen.findByRole("heading", { name: heading }),
    ).toBeInTheDocument();
  }
  const chart = screen.getByRole("img", { name: "Time between loads" });
  chart.focus();
  await user.keyboard("{ArrowRight}");
  expect(screen.getByText(/^under 30 s: /)).toBeInTheDocument();
  await user.click(
    screen.getByRole("button", { name: "Show Pace as a table" }),
  );
  expect(screen.queryByRole("img", { name: "Time between loads" })).toBeNull();
  expect(screen.getAllByRole("table").length).toBeGreaterThan(0);
});

it("adds a Plays column to the track tables when turned on", async () => {
  serve();
  localStorage.setItem("overtone.playsColumn", "true");
  resetStores();
  await renderApp();
  expect(
    await screen.findByRole("columnheader", { name: "Plays" }),
  ).toBeInTheDocument();
});

it("leaves the Plays column out without any history", async () => {
  backend.playHistoryReport.mockImplementation(async (q: HistoryQuery) =>
    emptyHistory(q),
  );
  localStorage.setItem("overtone.playsColumn", "true");
  resetStores();
  await renderApp();
  await waitFor(() => expect(backend.playHistoryReport).toHaveBeenCalled());
  expect(screen.queryByRole("columnheader", { name: "Plays" })).toBeNull();
});

async function openTab(level: string, tab?: string) {
  const { user } = await openPage();
  await screen.findByRole("heading", { name: "Your most played" });
  await user.click(screen.getByRole("tab", { name: level }));
  if (tab) await user.click(screen.getByRole("tab", { name: tab }));
  return user;
}

it("keeps searches, choices and loaded rows when switching tabs", async () => {
  serve();
  const user = await openTab("Explore");
  const search = screen.getByRole("searchbox", { name: "Find a track" });
  await user.type(search, "zz");
  await user.click(screen.getByRole("tab", { name: "Artists" }));
  expect(search).not.toBeVisible();
  await user.click(screen.getByRole("tab", { name: "Data" }));
  await user.click(screen.getByRole("tab", { name: "Compare" }));
  const period = screen.getByRole("combobox", { name: "Compare" });
  const options = within(period).getAllByRole<HTMLOptionElement>("option");
  const other = options.find((o) => !o.selected) as HTMLOptionElement;
  await user.selectOptions(period, other);
  await user.click(screen.getByRole("tab", { name: "Log" }));
  await screen.findByRole("grid", { name: "Every load" });
  expect(backend.playHistoryLog).toHaveBeenCalledOnce();
  await user.click(screen.getByRole("tab", { name: "Compare" }));
  expect(period).toBeVisible();
  expect(period).toHaveValue(other.value);
  await user.click(screen.getByRole("tab", { name: "Log" }));
  await user.click(screen.getByRole("tab", { name: "Explore" }));
  await user.click(screen.getByRole("tab", { name: "Tracks" }));
  expect(search).toBeVisible();
  expect(search).toHaveValue("zz");
  expect(backend.playHistoryLog).toHaveBeenCalledOnce();
});

it("tells a screen reader which row the arrow keys reach", async () => {
  serve();
  const user = await openTab("Explore");
  const grid = screen.getByRole("grid", { name: "Played tracks" });
  grid.focus();
  await user.keyboard("{ArrowDown}");
  const active = () =>
    document.getElementById(grid.getAttribute("aria-activedescendant") ?? "");
  expect(active()).toBe(within(grid).getAllByRole("row")[2]);
  await user.keyboard("{Enter}");
  const panel = await screen.findByRole("complementary", {
    name: "Track history",
  });
  await user.click(
    within(panel).getByRole("button", { name: "Close track history" }),
  );
  expect(grid).toHaveFocus();
  expect(active()).toBe(within(grid).getAllByRole("row")[2]);
});

it("shows what couldn't be read, beside what was added", async () => {
  serve();
  backend.importPlayHistory.mockResolvedValue({
    sources: [
      {
        path: "/a/master.sqlite",
        status: "imported",
        sessions: 3,
        message: "Couldn't read all of /a/master.sqlite: 1 time can't be right",
      },
      { path: "/b", status: "failed", sessions: 0, message: "Denied." },
    ],
    sessions_added: 1,
    entries_added: 9,
    entries_updated: 0,
  });
  const { user } = await openPage();
  // The page looked by itself, and says so on every level.
  const notice = await screen.findByText(/1 time can't be right\./);
  expect(notice).toHaveTextContent("Couldn't read /b: Denied.");
  await user.click(
    within(notice).getByRole("button", {
      name: "See where history comes from",
    }),
  );
  const places = screen
    .getByRole("heading", { name: /Where it comes from/ })
    .closest("section") as HTMLElement;
  expect(within(places).getByText("/b").closest("li")).toHaveTextContent(
    /Never read.*Denied\./,
  );
  const partly = history.import(true).sources[0].path;
  useHistory.setState({
    checked: {
      sources: [
        {
          path: partly,
          status: "imported",
          sessions: 3,
          message: "One is off",
        },
      ],
      sessions_added: 0,
      entries_added: 0,
      entries_updated: 0,
    },
  });
  expect(await within(places).findByText("One is off.")).toBeInTheDocument();
  await user.click(within(places).getByRole("button", { name: /Import/ }));
  expect(
    await within(places).findByText(
      /^Added 9 track loads from 1 new session\. .*right\. Couldn't read \/b/,
    ),
  ).toBeInTheDocument();
});

it("says when it couldn't look for new sets", async () => {
  serve();
  backend.importPlayHistory.mockRejectedValue({
    code: "library",
    message: "The library is locked.",
  });
  await openPage();
  expect(
    await screen.findByText(
      /Couldn't look for new sets: The library is locked/,
    ),
  ).toBeInTheDocument();
});

it("names the calendar's weekdays outside what scrolls, with a key", async () => {
  serve();
  await openTab("Data");
  const calendar = screen
    .getByRole("heading", { name: /Calendar/ })
    .closest("section") as HTMLElement;
  const monday = within(calendar).getByText("Mon");
  expect(monday.closest(".history-grid-scroll")).toBeNull();
  expect(within(calendar).getByText(/^No plays/)).toHaveTextContent(
    /^No plays\d+ plays?$/,
  );
});

it("keeps the made-up log to the period, counted or not", () => {
  const made = historyOf(() => ({ tracks: TRACKS, vibes: VIBES }));
  const query: HistoryQuery = {
    rules: DEFAULT_RULES,
    sets: "all",
    set: null,
    from: null,
    to: null,
  };
  const skipped = made.log(query).filter((row) => row.not_counted !== null);
  const date = skipped[Math.floor(skipped.length / 2)].date;
  const rows = made.log({ ...query, from: date, to: date });
  expect(rows.some((row) => row.not_counted !== null)).toBe(true);
  expect(
    rows.filter((row) => row.not_counted !== null && row.date !== date),
  ).toEqual([]);
});

it("links a reviewed candidate and refreshes the history", async () => {
  serve();
  const { user } = await openPage();
  await user.click(await screen.findByRole("tab", { name: /^Data$/ }));
  await user.click(screen.getByRole("tab", { name: /^Matches$/ }));
  await user.click(
    (await screen.findAllByRole("button", { name: /Several tracks fit/ }))[0],
  );
  await user.click(
    (await screen.findAllByRole("button", { name: "Link track" }))[0],
  );
  expect(backend.decidePlayHistoryMatch).toHaveBeenCalledWith(
    expect.any(Number),
    expect.any(Number),
    "associate",
  );
  const linked = await screen.findByRole("button", { name: /Manually linked/ });
  expect(linked).toHaveAttribute("aria-expanded", "true");
  await user.click(screen.getByRole("button", { name: "Clear link" }));
  await waitFor(() =>
    expect(backend.decidePlayHistoryMatch).toHaveBeenLastCalledWith(
      expect.any(Number),
      expect.any(Number),
      "clear",
    ),
  );
});

it("preloads the default report in the background without reading Serato", async () => {
  serve();
  vi.useFakeTimers();
  try {
    const cancel = preloadHistory();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(250);
    });
    cancel();
    expect(useHistory.getState().report).not.toBeNull();
    expect(backend.playHistoryReport).toHaveBeenCalledTimes(1);
    expect(backend.importPlayHistory).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
  }

  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "History" }));
  // Cached data renders immediately without the first-load placeholder.
  expect(
    screen.getByRole("heading", { name: "Your most played" }),
  ).toBeInTheDocument();
  expect(screen.queryByText("Reading your history…")).toBeNull();
  await waitFor(() =>
    expect(backend.importPlayHistory).toHaveBeenCalledWith(true),
  );
});

it("ignores stale preloaded reports after a mutation or reset", async () => {
  serve();
  vi.useFakeTimers();
  try {
    let resolveStale!: (value: ReturnType<typeof emptyHistory>) => void;
    const stale = new Promise<ReturnType<typeof emptyHistory>>((resolve) => {
      resolveStale = resolve;
    });
    const fresh = history.report({
      rules: DEFAULT_RULES,
      sets: "all",
      set: null,
      from: null,
      to: null,
    });
    backend.playHistoryReport
      .mockImplementationOnce(() => stale)
      .mockImplementationOnce(async () => fresh);

    const cancel = preloadHistory();
    await vi.advanceTimersByTimeAsync(250);
    cancel();
    expect(backend.playHistoryReport).toHaveBeenCalledTimes(1);

    // A mutation starts a fresh fetch instead of reusing the stale in-flight one.
    await historyChanged();
    expect(backend.playHistoryReport).toHaveBeenCalledTimes(2);
    expect(useHistory.getState().report).toEqual(fresh);

    // Resolving the stale request afterwards must not overwrite the fresh state.
    resolveStale(emptyHistory(fresh.query));
    await vi.advanceTimersByTimeAsync(0);
    expect(useHistory.getState().report).toEqual(fresh);

    // Same for resetHistory() while a preload is in flight.
    let resolveBeforeReset!: (value: ReturnType<typeof emptyHistory>) => void;
    backend.playHistoryReport.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveBeforeReset = resolve;
        }),
    );
    resetHistory();
    const cancelAgain = preloadHistory();
    await vi.advanceTimersByTimeAsync(250);
    cancelAgain();
    resetHistory();
    resolveBeforeReset(fresh);
    await vi.advanceTimersByTimeAsync(0);
    expect(useHistory.getState().report).toBeNull();
    expect(useHistory.getState().played).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});
