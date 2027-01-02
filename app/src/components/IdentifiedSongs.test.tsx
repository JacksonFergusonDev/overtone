import { act, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { DjSet } from "../bindings/DjSet";
import type { IdentifiedSong } from "../bindings/IdentifiedSong";
import type { TrackTags } from "../bindings/TrackTags";
import { useIdentify } from "../store/identify";
import { updateSetNotes, useSets } from "../store/sets";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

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
  chapters: [],
  chapters_from_cue: false,
  source_url: null,
  description: null,
};

const song: IdentifiedSong = {
  provider: "shazam",
  title: "Roots",
  artist: "Myselor",
  isrc: null,
  url: "https://www.shazam.com/track/1/roots",
  speed_percent: 3.0,
  heard_at_sec: 88,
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
  useIdentify.setState({
    provider: null,
    running: null,
    results: new Map(),
    misses: new Map(),
  });
  backend.setCatalog.mockResolvedValue({
    folders: [set.folder],
    recordings: [set],
    unavailable: [],
  });
  backend.setAnalysis.mockResolvedValue({
    duration_sec: 3600,
    waveform: [],
    stereo: "stereo",
    full_scale_percent: 0,
    bass_percent: 25,
    stereo_difference_db: -6,
    skipped_packets: 0,
  });
});

async function openSet() {
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Sets" }));
  await user.click(
    await screen.findByRole("button", { name: /Festival recording/ }),
  );
  const identify = () =>
    user.click(screen.getByRole("button", { name: "Identify song" }));
  const moveTo = (position: number) =>
    act(() => updateSetNotes(set.path, { position }));
  return { user, identify, moveTo };
}

it("sends nothing until identification is turned on", async () => {
  const { user, identify } = await openSet();
  await identify();
  await user.click(await screen.findByRole("button", { name: "Cancel" }));
  expect(backend.setIdentifyProvider).not.toHaveBeenCalled();
  expect(backend.identifySetSong).not.toHaveBeenCalled();

  backend.identifySetSong.mockResolvedValue(song);
  await identify();
  await user.click(await screen.findByRole("button", { name: "Turn on" }));
  await waitFor(() =>
    expect(backend.identifySetSong).toHaveBeenCalledWith(set.path, 0),
  );
  expect(backend.setIdentifyProvider).toHaveBeenCalledWith("shazam");
});

it("keeps a found song and doesn't ask about the same moment again", async () => {
  backend.identifyProvider.mockResolvedValue("shazam");
  backend.identifySetSong.mockResolvedValue(song);
  const { user, identify, moveTo } = await openSet();
  moveTo(100);
  await identify();
  const list = await screen.findByRole("region", { name: "Identified songs" });
  expect(within(list).getByText(/Myselor – Roots/)).toBeInTheDocument();
  expect(within(list).getByText(/3\.0% faster/)).toBeInTheDocument();
  expect(within(list).getByRole("link", { name: "Shazam" })).toHaveAttribute(
    "href",
    song.url,
  );

  moveTo(103);
  await identify();
  expect(backend.identifySetSong).toHaveBeenCalledTimes(1);

  await user.click(
    within(list).getByRole("button", { name: "Remove Myselor – Roots" }),
  );
  expect(list).not.toBeInTheDocument();
});

it("doesn't repeat a lookup that found nothing until the playhead moves", async () => {
  backend.identifyProvider.mockResolvedValue("shazam");
  backend.identifySetSong.mockResolvedValue(null);
  const { identify, moveTo } = await openSet();
  moveTo(100);
  await identify();
  expect(await screen.findByText(/^No match\./)).toBeInTheDocument();
  await identify();
  expect(await screen.findByText(/^No match here\./)).toBeInTheDocument();
  expect(backend.identifySetSong).toHaveBeenCalledTimes(1);
  moveTo(130);
  await identify();
  expect(backend.identifySetSong).toHaveBeenCalledTimes(2);
});

it("says when to try again after a limit, and allows one lookup at a time", async () => {
  backend.identifyProvider.mockResolvedValue("shazam");
  let fail: (error: unknown) => void = () => {};
  backend.identifySetSong.mockReturnValue(
    new Promise((_, reject) => {
      fail = reject;
    }),
  );
  const { identify } = await openSet();
  await identify();
  expect(
    await screen.findByRole("button", { name: "Identifying…" }),
  ).toBeDisabled();
  const message = "Try again in about 5 minutes.";
  act(() => fail({ code: "rate_limited", message }));
  expect(await screen.findByText(message)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Identify song" })).toBeEnabled();
});
