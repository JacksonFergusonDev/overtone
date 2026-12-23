import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { confirmAction } from "../store/confirm";
import { useJobs } from "../store/jobs";
import { useLibrary } from "../store/library";
import { setView, showVibe, useUi } from "../store/ui";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

const nav = () => screen.getByRole("navigation", { name: "Main" });
const region = (name: string) => screen.getByRole("region", { name });

describe("Vibes home", () => {
  it("adds up each branch, counting a track once, and opens a vibe", async () => {
    const { user } = await renderApp({ startAtHome: true });
    const list = within(region("Vibes")).getByRole("list", {
      name: "Your vibes",
    });
    // Alpha is in Dubs and Bravo in Dubs/Deep.
    expect(
      within(list).getByRole("button", { name: /^Dubs\s*2 tracks · 10 min$/ }),
    ).toBeInTheDocument();
    await user.click(within(list).getByRole("button", { name: "Deep" }));
    expect(useUi.getState()).toMatchObject({ view: "library", vibeFilter: 2 });
  });

  it("links to the tracks waiting for review", async () => {
    const { user } = await renderApp({ startAtHome: true });
    await user.click(screen.getByRole("button", { name: "Review them" }));
    expect(useUi.getState().view).toBe("review");
  });

  it("sends an empty library to Settings", async () => {
    backend.listTracks.mockResolvedValue([]);
    const { user } = await renderApp({ startAtHome: true });
    await user.click(screen.getByRole("button", { name: "Open Settings" }));
    expect(useUi.getState().view).toBe("settings");
  });

  it("explains how to make the first vibe", async () => {
    backend.listVibes.mockResolvedValue([]);
    await renderApp({ startAtHome: true });
    expect(
      screen.getByRole("heading", { name: "Make your first vibe" }),
    ).toBeVisible();
  });
});

describe("Finding your way", () => {
  it("keeps the vibe marked in the sidebar while you inspect a track", async () => {
    const { user } = await renderApp();
    act(() => showVibe(1));
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    await user.click(screen.getByRole("button", { name: "Inspect" }));
    expect(useUi.getState().view).toBe("inspect");
    expect(
      within(nav()).getByRole("button", { name: /^Dubs/ }),
    ).toHaveAttribute("aria-current", "page");
  });

  it("goes back from the visualizer to where you were", async () => {
    const { user } = await renderApp();
    act(() => showVibe(1));
    const button = screen.getByRole("button", { name: "Open 3D Visualizer" });
    await user.click(button);
    expect(useUi.getState().view).toBe("visualizer");
    await user.click(button);
    expect(useUi.getState()).toMatchObject({ view: "library", vibeFilter: 1 });
  });

  it("offers to clear filters that hide everything", async () => {
    const { user } = await renderApp();
    await user.type(screen.getByRole("searchbox"), "zzzz");
    await user.click(
      await screen.findByRole("button", { name: "Clear search and filters" }),
    );
    expect(await screen.findByRole("row", { name: /Alpha/ })).toBeVisible();
    expect(screen.getByRole("searchbox")).toHaveValue("");
  });

  it("jumps between the sections of Settings", async () => {
    const { user } = await renderApp();
    act(() => setView("settings"));
    const sections = screen.getByRole("navigation", {
      name: "Settings sections",
    });
    await user.click(
      within(sections).getByRole("button", { name: "Appearance" }),
    );
    expect(screen.getByRole("group", { name: "Appearance" })).toHaveFocus();
  });
});

describe("Vibe menu", () => {
  it("opens on right-click and renames", async () => {
    const { user } = await renderApp();
    const row = within(nav()).getByRole("button", { name: /^Warmup/ });
    fireEvent.contextMenu(row);
    const menu = screen.getByRole("menu");
    expect(
      within(menu)
        .getAllByRole("menuitem")
        .map((item) => item.textContent),
    ).toEqual(["New Vibe Inside…", "Rename…", "Move To…", "Delete…"]);
    await user.click(within(menu).getByRole("menuitem", { name: "Rename…" }));
    expect(within(nav()).getByRole("textbox")).toHaveValue("Warmup");
  });

  it("starts a nested vibe with its parent filled in", async () => {
    const { user } = await renderApp();
    await user.click(
      within(nav()).getByRole("button", { name: "Actions for Warmup" }),
    );
    await user.click(
      screen.getByRole("menuitem", { name: "New Vibe Inside…" }),
    );
    expect(within(nav()).getByRole("textbox")).toHaveValue("Warmup/");
  });
});

describe("Keyboard and focus", () => {
  it("puts the arrow keys in the table that a shortcut opens", async () => {
    const { user } = await renderApp({ startAtHome: true });
    await user.keyboard("{Control>}1{/Control}");
    await waitFor(() => expect(screen.getByRole("grid")).toHaveFocus());
    await user.keyboard("{ArrowDown}");
    expect(useUi.getState().tables.library.selection.cursor).not.toBeNull();
  });

  it("moves through a menu with the arrow keys and gives focus back", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    const table = document.activeElement;
    await user.keyboard("{Shift>}{F10}{/Shift}");
    const menu = screen.getByRole("menu");
    expect(menu).toHaveFocus();
    const items = within(menu)
      .getAllByRole("menuitem")
      .filter((item) => !(item as HTMLButtonElement).disabled);
    await user.keyboard("{ArrowDown}");
    expect(items[0]).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(items.at(-1)).toHaveFocus();
    // The table's own shortcuts wait until the menu closes.
    await user.keyboard("t");
    expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(table).toHaveFocus();
  });

  it("keeps Tab inside a dialog and starts a risky one on Cancel", async () => {
    const { user } = await renderApp();
    let answer: Promise<boolean>;
    act(() => {
      answer = confirmAction({
        title: "Delete it?",
        body: "Gone for good.",
        confirmLabel: "Delete",
        danger: true,
      });
    });
    const dialog = screen.getByRole("alertdialog");
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    expect(cancel).toHaveFocus();
    for (let i = 0; i < 4; i += 1) {
      await user.tab();
      expect(dialog).toContainElement(document.activeElement as HTMLElement);
    }
    await user.click(cancel);
    await expect(answer!).resolves.toBe(false);
  });

  it("lets Space press a focused button instead of starting playback", async () => {
    const { user } = await renderApp();
    within(nav()).getByRole("button", { name: "Settings" }).focus();
    await user.keyboard(" ");
    expect(useUi.getState().view).toBe("settings");
    expect(backend.playerLoad).not.toHaveBeenCalled();
  });

  it("undoes a vibe drop with the toast's shortcut", async () => {
    const { user } = await renderApp();
    const { addVibeToTracks } = await import("../store/actions");
    await act(() => addVibeToTracks([1], 3));
    expect(useLibrary.getState().tracks.get(1)?.vibes).toContain(3);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() =>
      expect(useLibrary.getState().tracks.get(1)?.vibes).toEqual([1]),
    );
    expect(backend.unassignVibe).toHaveBeenCalledWith([1], 3);
  });
});

it("shows a background job with a way to cancel it", async () => {
  const { user } = await renderApp();
  const name = "Cancel the background job";
  expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
  act(() =>
    useJobs.setState({
      background: {
        ...useJobs.getState().background,
        kind: "lookup",
        running: true,
        done: 1,
        total: 5,
      },
    }),
  );
  await user.click(screen.getByRole("button", { name }));
  expect(backend.cancelAudit).toHaveBeenCalledOnce();
  expect(screen.getByRole("button", { name })).toBeDisabled();
});
