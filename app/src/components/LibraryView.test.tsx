import { screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { playingTrackId, usePlayer } from "../store/player";
import { useToasts } from "../store/toasts";
import { backend, resetBackend } from "../test/backendMock";
import { quality, TRACKS } from "../test/fixtures";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

const grid = () => screen.getByRole("grid", { name: "All Tracks" });
const titles = () =>
  within(grid())
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("gridcell")[1].textContent);
const selectedTitles = () =>
  within(grid())
    .getAllByRole("row")
    .filter((row) => row.getAttribute("aria-selected") === "true")
    .map((row) => within(row).getAllByRole("gridcell")[1].textContent);

describe("Library view", () => {
  it("renders every track with its verdict and vibe pills", async () => {
    await renderApp();
    // Sorted by artist (Vee, Wim, Xavi, Yara, Zed).
    expect(titles()).toEqual(["Echo", "Delta", "Charlie", "Bravo", "Alpha"]);
    const bravo = screen.getByRole("row", { name: /Bravo/ });
    expect(within(bravo).getByText("Suspect")).toBeInTheDocument();
    expect(within(bravo).getByText("Dubs/Deep")).toBeInTheDocument();
    expect(
      within(screen.getByRole("row", { name: /Echo/ })).getByText(/OK/),
    ).toBeInTheDocument();
    expect(
      within(screen.getByRole("row", { name: /Delta/ })).getByLabelText(
        "File missing",
      ),
    ).toBeInTheDocument();
  });

  it("sorts when you click a column header", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Title" }));
    expect(titles()).toEqual(["Alpha", "Bravo", "Charlie", "Delta", "Echo"]);
    expect(screen.getByRole("columnheader", { name: /Title/ })).toHaveAttribute(
      "aria-sort",
      "ascending",
    );
    await user.click(screen.getByRole("button", { name: /Title/ }));
    expect(titles()).toEqual(["Echo", "Delta", "Charlie", "Bravo", "Alpha"]);
  });

  it("filters to the tracks whose beat grid is flagged", async () => {
    backend.listTracks.mockResolvedValue(
      TRACKS.map((track) =>
        track.tags.title === "Bravo"
          ? {
              ...track,
              key_bpm: { ...track.key_bpm, bpm_review: "beats_disagree" },
            }
          : track,
      ),
    );
    const { user } = await renderApp();
    const chip = screen.getByRole("button", { name: /Check grid/ });
    expect(chip).toHaveTextContent("1");
    await user.click(chip);
    expect(titles()).toEqual(["Bravo"]);
    await user.click(chip);
    expect(titles()).toHaveLength(5);
  });

  it("filters to zero-padded bit-depth tracks with the Padded chip", async () => {
    backend.listTracks.mockResolvedValue(
      TRACKS.map((track) =>
        track.tags.title === "Alpha"
          ? {
              ...track,
              quality: quality({ verdict: "pass", bit_depth_padded: true }),
            }
          : track,
      ),
    );
    const { user } = await renderApp();
    const chip = screen.getByRole("button", { name: /^Padded/ });
    expect(chip).toHaveTextContent("1");
    await user.click(chip);
    expect(chip).toHaveAttribute("aria-pressed", "true");
    expect(titles()).toEqual(["Alpha"]);
    await user.click(chip);
    expect(titles()).toHaveLength(5);
  });

  it("hides the Padded chip when no tracks are padded", async () => {
    await renderApp();
    expect(
      screen.queryByRole("button", { name: /^Padded/ }),
    ).not.toBeInTheDocument();
  });

  it("moves and extends the selection with the keyboard", async () => {
    const { user } = await renderApp();
    grid().focus();
    await user.keyboard("{ArrowDown}");
    expect(selectedTitles()).toEqual(["Echo"]);
    await user.keyboard("{Shift>}{ArrowDown}{ArrowDown}{/Shift}");
    expect(selectedTitles()).toEqual(["Echo", "Delta", "Charlie"]);
    const charlie = screen.getByRole("row", { name: /Charlie/ });
    expect(grid()).toHaveAttribute("aria-activedescendant", charlie.id);
    await user.keyboard("{ArrowUp}");
    expect(selectedTitles()).toEqual(["Delta"]);
    await user.keyboard("{End}");
    expect(selectedTitles()).toEqual(["Alpha"]);
    await user.keyboard("{Escape}");
    expect(selectedTitles()).toEqual([]);
  });

  it("selects with click, shift-click, and cmd-click", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Delta/ }));
    await user.keyboard("{Shift>}");
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    await user.keyboard("{/Shift}");
    expect(selectedTitles()).toEqual(["Delta", "Charlie", "Bravo"]);
    await user.keyboard("{Control>}");
    await user.click(screen.getByRole("row", { name: /Charlie/ }));
    await user.keyboard("{/Control}");
    expect(selectedTitles()).toEqual(["Delta", "Bravo"]);
  });

  it("plays the focused track with Enter and refuses missing files", async () => {
    const { user } = await renderApp();
    await user.dblClick(screen.getByRole("row", { name: /Charlie/ }));
    expect(playingTrackId(usePlayer.getState())).toBe(3);
    grid().focus();
    await user.keyboard("{ArrowUp}{Enter}");
    // Delta's file is missing, so playback stays on Charlie.
    expect(playingTrackId(usePlayer.getState())).toBe(3);
    expect(useToasts.getState().toasts.at(-1)?.message).toMatch(/missing/);
    await user.keyboard("j");
    expect(playingTrackId(usePlayer.getState())).toBe(2);
  });

  it("filters by text and by a sidebar vibe including nested vibes", async () => {
    const { user } = await renderApp();
    await user.type(screen.getByRole("searchbox"), "yara");
    expect(titles()).toEqual(["Bravo"]);
    await user.clear(screen.getByRole("searchbox"));
    await user.click(screen.getByRole("button", { name: /^Dubs/ }));
    expect(screen.getByRole("grid", { name: "Dubs" })).toBeInTheDocument();
    const rows = within(screen.getByRole("grid", { name: "Dubs" }))
      .getAllByRole("row")
      .slice(1);
    expect(
      rows.map((row) => within(row).getAllByRole("gridcell")[1].textContent),
    ).toEqual(["Bravo", "Alpha"]);
    expect(backend.listTracks).toHaveBeenCalledTimes(1);
  });

  it("shows only damaged tracks with the Damaged chip", async () => {
    backend.damagedTracks.mockResolvedValue([3]);
    const { user } = await renderApp();
    const chip = screen.getByRole("button", { name: /^Damaged/ });
    expect(chip).toHaveTextContent("1");
    await user.click(chip);
    expect(chip).toHaveAttribute("aria-pressed", "true");
    expect(titles()).toEqual(["Charlie"]);
    await user.click(chip);
    expect(titles()).toHaveLength(5);
  });

  it("shows only tracks DJ apps may refuse with the May not import chip", async () => {
    backend.importProblemTracks.mockResolvedValue([2]);
    const { user } = await renderApp();
    const chip = screen.getByRole("button", { name: /^May not import/ });
    expect(chip).toHaveTextContent("1");
    await user.click(chip);
    expect(titles()).toEqual(["Bravo"]);
    await user.click(chip);
    expect(titles()).toHaveLength(5);
  });

  it("filters to zero-padded bit-depth tracks with the Padded chip", async () => {
    backend.listTracks.mockResolvedValue(
      TRACKS.map((track) =>
        track.tags.title === "Alpha"
          ? {
              ...track,
              quality: quality({ verdict: "pass", bit_depth_padded: true }),
            }
          : track,
      ),
    );
    const { user } = await renderApp();
    const chip = screen.getByRole("button", { name: /^Padded/ });
    expect(chip).toHaveTextContent("1");
    await user.click(chip);
    expect(chip).toHaveAttribute("aria-pressed", "true");
    expect(titles()).toEqual(["Alpha"]);
    await user.click(chip);
    expect(titles()).toHaveLength(5);
  });

  it("hides the Padded chip when no tracks are padded", async () => {
    await renderApp();
    expect(
      screen.queryByRole("button", { name: /^Padded/ }),
    ).not.toBeInTheDocument();
  });

  it("hides the Damaged chip when no check found errors", async () => {
    await renderApp();
    expect(
      screen.queryByRole("button", { name: /^Damaged/ }),
    ).not.toBeInTheDocument();
  });

  it("shows Intro and Outro and filters on track maps once tracks are mapped", async () => {
    const summary = {
      bpm: 124,
      sections: 9,
      vocal_free_intro_bars: 8,
      vocal_free_outro_bars: 16,
      drumless_intro_bars: 0,
      drumless_outro_bars: 4,
      instrumental: false,
      variable_tempo: false,
    };
    backend.musicSummaries.mockResolvedValue([
      { track_id: 1, summary: { ...summary, instrumental: true } },
      {
        track_id: 2,
        summary: {
          ...summary,
          vocal_free_intro_bars: 32,
          drumless_outro_bars: 0,
        },
      },
      {
        track_id: 3,
        summary: {
          ...summary,
          vocal_free_outro_bars: 12,
          variable_tempo: true,
        },
      },
    ]);
    const { user } = await renderApp();
    expect(
      await within(grid()).findByRole("columnheader", { name: "Intro" }),
    ).toBeInTheDocument();
    const outro = within(grid()).getByTitle(
      "12 bars without vocals 4 bars without drums",
    );
    expect(outro).toHaveTextContent("12");

    const longIntro = screen.getByRole("button", { name: "Long intro" });
    await user.click(longIntro);
    expect(titles()).toEqual(["Bravo", "Alpha"]);
    await user.click(screen.getByRole("button", { name: "Tempo moves" }));
    expect(titles()).toEqual(["Charlie"]);
    await user.click(screen.getByRole("button", { name: "Tempo moves" }));
    expect(titles()).toHaveLength(5);
  });

  it("shows no track map columns or filters without maps", async () => {
    await renderApp();
    expect(
      within(grid()).queryByRole("columnheader", { name: "Intro" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Long intro" }),
    ).not.toBeInTheDocument();
  });
});
