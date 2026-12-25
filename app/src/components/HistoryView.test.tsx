import { screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { HistoryQuery } from "../bindings/HistoryQuery";
import { backend, resetBackend } from "../test/backendMock";
import { TRACKS, VIBES } from "../test/fixtures";
import { emptyHistory, historyOf } from "../test/playHistory";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));
const save = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save }));

let history: ReturnType<typeof historyOf>;

function serve() {
  history = historyOf(() => ({ tracks: TRACKS, vibes: VIBES }));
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
