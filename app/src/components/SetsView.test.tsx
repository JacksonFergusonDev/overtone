import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { DjSet } from "../bindings/DjSet";
import { resetStores, renderApp } from "../test/render";
import { backend, resetBackend } from "../test/backendMock";
import { type TrackTags } from "../bindings/TrackTags";
import {
  changeSetsFolder,
  refreshSets,
  selectSet,
  useSets,
} from "../store/sets";

vi.mock("../lib/backend", () => import("../test/backendMock"));

const set: DjSet = {
  path: "/sets/Mix.opus",
  folder: "/sets",
  relative_path: "Mix.opus",
  title: "Festival recording",
  properties: {
    format: "opus",
    sample_rate_hz: 48000,
    bit_depth: null,
    channels: 2,
    bitrate_kbps: 158,
    duration_ms: 3600000,
  },
  tags: { artist: "Test DJ" } as TrackTags,
  added_at: 1,
  modified_at: 1,
  revision: "v1",
  chapters: [
    { start_sec: 0, title: "Intro" },
    { start_sec: 754, title: "Unreleased roller" },
  ],
  chapters_from_cue: false,
  source_url: "https://example.com/set",
  description:
    "Recorded live;https://example.com/set\nMore at https://example.net/details",
};

beforeEach(() => {
  resetBackend();
  resetStores();
  localStorage.clear();
  useSets.setState({
    catalog: null,
    selected: null,
    notes: new Map(),
    analyses: new Map(),
    error: null,
  });
  backend.setCatalog.mockResolvedValue({
    folders: [set.folder],
    recordings: [set],
    unavailable: [],
  });
  backend.setAnalysis.mockResolvedValue({
    duration_sec: 3600,
    waveform: [],
    stereo: "near_mono",
    full_scale_percent: 0,
    bass_percent: 25,
    stereo_difference_db: -50,
    skipped_packets: 0,
  });
  backend.setPlay.mockImplementation(async (_path, position) => ({
    artwork: null,
    playing: false,
    position_sec: position,
    duration_sec: 3600,
    volume: 0.8,
    ended: false,
    error: null,
  }));
});

it("finds a set by chapter title, seeks directly to it, and keeps it out of All Tracks", async () => {
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Sets" }));
  await screen.findByRole("button", { name: /Festival recording/ });
  await user.type(
    screen.getByRole("searchbox", { name: "Find sets or chapters" }),
    "roller",
  );
  await user.click(
    screen.getByRole("button", { name: /12:34 Unreleased roller/ }),
  );
  const detail = screen.getByRole("article", { name: "Set details" });
  expect(
    await within(detail).findByRole("heading", { name: "Festival recording" }),
  ).toBeVisible();
  expect(backend.setPlay).toHaveBeenCalledWith(set.path, 754);
  const chapter = within(detail).getByRole("button", {
    name: /12:34 Unreleased roller/,
  });
  expect(chapter).toHaveAttribute("aria-current", "true");
  expect(
    within(detail).getByText("Nearly mono despite two channels"),
  ).toBeVisible();
  expect(
    within(detail).getAllByRole("link", { name: "https://example.com/set" }),
  ).toHaveLength(1);
  expect(
    within(detail).getByRole("link", { name: "https://example.net/details" }),
  ).toHaveAttribute("href", "https://example.net/details");
  const lookup = within(detail).getByLabelText("Look up Unreleased roller");
  await user.click(lookup);
  const soundCloud = within(lookup.parentElement!).getByRole("link", {
    name: "SoundCloud",
  });
  const searchUrl =
    "https://soundcloud.com/search/sounds?q=Unreleased%20roller";
  expect(soundCloud).toHaveAttribute("href", searchUrl);
  await user.click(soundCloud);
  expect(backend.setOpenLink).toHaveBeenCalledWith(searchUrl, true);
  await user.click(
    within(lookup.parentElement!).getByRole("link", { name: "Spotify" }),
  );
  expect(backend.setOpenLink).toHaveBeenCalledWith(
    "https://open.spotify.com/search/Unreleased%20roller",
    true,
  );
  const appleMusic = "https://music.apple.com/search?term=Unreleased%20roller";
  expect(
    within(lookup.parentElement!).queryByRole("link", {
      name: /^Apple Music$/,
    }),
  ).toBeNull();
  await user.click(
    within(lookup.parentElement!).getByRole("link", {
      name: "Apple Music on web",
    }),
  );
  expect(backend.setOpenLink).toHaveBeenLastCalledWith(appleMusic, false);
  await user.click(screen.getByRole("button", { name: /^All Tracks/ }));
  expect(screen.getByRole("grid", { name: "All Tracks" })).toBeVisible();
  expect(screen.queryByRole("row", { name: /Festival recording/ })).toBeNull();
});

it("keeps a named bookmark and a pasted tracklist in local listening notes", async () => {
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Sets" }));
  await user.click(
    await screen.findByRole("button", { name: /Festival recording/ }),
  );
  await user.click(screen.getByRole("button", { name: "Add bookmark" }));
  await user.type(
    screen.getByRole("textbox", { name: "Bookmark name at 0:00" }),
    "Check transition",
  );
  await user.click(screen.getByRole("button", { name: "Paste tracklist" }));
  fireEvent.change(
    screen.getByRole("textbox", { name: /One entry per line/ }),
    { target: { value: "22:15 Another ID" } },
  );
  await user.click(screen.getByRole("button", { name: "Save tracklist" }));
  expect(
    screen.getByRole("button", { name: /22:15 Another ID/ }),
  ).toBeVisible();
  const saved = JSON.parse(
    localStorage.getItem("overtone.set.notes:" + set.path) ?? "{}",
  );
  expect(saved.bookmarks[0].title).toBe("Check transition");
  expect(saved.tracklist[0].start_sec).toBe(1335);
});

it("prepares sets on startup, plays a double-clicked recording, and filters personal genres", async () => {
  backend.setCatalog.mockResolvedValue({
    folders: [set.folder],
    recordings: [{ ...set, revision: "v2" }],
    unavailable: [],
  });
  const { user } = await renderApp();
  expect(backend.setCatalog).toHaveBeenCalled();
  await waitFor(() =>
    expect(backend.setPrepareAnalysis).toHaveBeenCalledWith(set.path),
  );
  await user.click(screen.getByRole("button", { name: "Sets" }));
  await user.dblClick(
    await screen.findByRole("button", { name: /Festival recording/ }),
  );
  expect(backend.setPlay).toHaveBeenCalledWith(set.path, 0);
  await user.type(screen.getByRole("combobox", { name: "Genre" }), "UKG");
  await user.click(screen.getByRole("button", { name: "Save genre" }));
  await user.selectOptions(
    screen.getByRole("combobox", { name: "Filter sets by genre" }),
    "UKG",
  );
  expect(
    screen.getByRole("button", { name: /Festival recording/ }),
  ).toBeVisible();
});

it("shows root-relative folder labels and keeps playback separate from the selected row", async () => {
  const nested = {
    ...set,
    title: "Club recording",
    path: "/sets/2026/Club/Mix.opus",
    relative_path: "2026/Club/Mix.opus",
  };
  backend.setCatalog.mockResolvedValue({
    folders: [set.folder],
    recordings: [set, nested],
    unavailable: [],
  });
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Sets" }));
  const list = await screen.findByRole("list", { name: "Recently added" });
  const row = within(list).getByRole("button", { name: /Festival recording/ });
  const other = within(list).getByRole("button", { name: /Club recording/ });
  const folders = screen.getByRole("combobox", { name: "Browse sets folder" });
  expect(
    within(folders).getByRole("option", { name: "2026/Club" }),
  ).toHaveValue("/sets/2026/Club");

  await user.dblClick(row);
  await user.click(other);
  expect(row).toHaveAttribute("data-in-player", "true");
  expect(row).not.toHaveAttribute("aria-current");
  expect(other).toHaveAttribute("aria-current", "page");
  expect(other).not.toHaveAttribute("data-in-player");

  await user.selectOptions(folders, "/sets/2026/Club");
  expect(row).not.toBeInTheDocument();
  expect(other).toBeVisible();
});

it("shows an Android waveform preview while full analysis is still pending", async () => {
  const platform = vi
    .spyOn(navigator, "userAgent", "get")
    .mockReturnValue("Android");
  let finish = () => {};
  const report = await backend.setAnalysis(set.path);
  backend.setAnalysis.mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = () => resolve(report);
      }),
  );
  backend.setWaveformPreview.mockResolvedValue([[-0.2, 0.3]]);
  try {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Sets" }));
    await user.click(
      await screen.findByRole("button", { name: /Festival recording/ }),
    );
    expect(await screen.findByText("Showing waveform preview…")).toBeVisible();
    expect(backend.setWaveformPreview).toHaveBeenCalledWith(set.path);
    finish();
    await waitFor(() =>
      expect(screen.queryByText("Showing waveform preview…")).toBeNull(),
    );
  } finally {
    finish();
    platform.mockRestore();
  }
});

it("shows every set again when the filtered folder is removed", async () => {
  const other = {
    ...set,
    path: "/other/Second.opus",
    folder: "/other",
    relative_path: "Second.opus",
    title: "Second recording",
  };
  backend.setCatalog.mockResolvedValue({
    folders: [set.folder, other.folder],
    recordings: [set, other],
    unavailable: [],
  });
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Sets" }));
  await user.selectOptions(
    await screen.findByRole("combobox", { name: "Browse sets folder" }),
    other.folder,
  );
  expect(
    screen.queryByRole("button", { name: /Festival recording/ }),
  ).toBeNull();
  backend.setCatalog.mockResolvedValue({
    folders: [set.folder],
    recordings: [set],
    unavailable: [],
  });
  await act(() => refreshSets());
  expect(
    screen.getByRole("button", { name: /Festival recording/ }),
  ).toBeVisible();
  expect(screen.queryByText("No sets match.")).toBeNull();
});

it("keeps an unsaved tracklist and genre while another set is open", async () => {
  const other = { ...set, path: "/sets/Other.opus", title: "Warehouse" };
  backend.setCatalog.mockResolvedValue({
    folders: [set.folder],
    recordings: [set, other],
    unavailable: [],
  });
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Sets" }));
  await user.click(
    await screen.findByRole("button", { name: /Festival recording/ }),
  );
  await user.click(screen.getByRole("button", { name: "Paste tracklist" }));
  const tracklist = () =>
    screen.queryByRole("textbox", { name: /One entry per line/ });
  fireEvent.change(tracklist()!, { target: { value: "22:15 Another ID" } });
  await user.type(screen.getByRole("combobox", { name: "Genre" }), "Dub");

  // As ⌘ L does while another set plays.
  act(() => selectSet(other.path));
  expect(tracklist()).toBeNull();
  expect(screen.getByRole("combobox", { name: "Genre" })).toHaveValue("");
  act(() => selectSet(set.path));
  expect(tracklist()).toHaveValue("22:15 Another ID");
  expect(screen.getByRole("combobox", { name: "Genre" })).toHaveValue("Dub");

  await user.click(screen.getByRole("button", { name: "Save tracklist" }));
  expect(tracklist()).toBeNull();
  await user.click(screen.getByRole("button", { name: "Edit tracklist" }));
  expect(tracklist()).toHaveValue("22:15 Another ID");
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(tracklist()).toBeNull();
});

it("shows why a folder wasn't added while the folder list is closed", async () => {
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Sets" }));
  await screen.findByRole("button", { name: /Festival recording/ });
  backend.setAddFolder.mockRejectedValueOnce(new Error("no permission"));
  await act(() => changeSetsFolder("/private"));
  expect(
    screen.getByText("Sets folders").closest("details"),
  ).not.toHaveAttribute("open");
  const alert = screen.getByRole("alert");
  expect(alert).toHaveTextContent("Couldn't add the folder: no permission");
  expect(alert).toBeVisible();
});
