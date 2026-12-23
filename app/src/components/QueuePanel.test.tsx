import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { handleAndroidBack } from "../lib/androidBack";
import { usePlayer } from "../store/player";
import { useQueue } from "../store/queue";
import { setView, useUi } from "../store/ui";
import { resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

const row = (title: string) =>
  within(screen.getByRole("grid", { name: "All Tracks" }))
    .getByText(title)
    .closest<HTMLElement>("[role=row]")!;

const titlesIn = (name: string) => {
  const list = screen.queryByRole("list", { name });
  return list
    ? within(list)
        .getAllByRole("button", { name: /^Play / })
        .map((button) => button.getAttribute("aria-label")!.slice(5))
    : [];
};

const queuedTitles = () => titlesIn("Next in queue");
const listTitles = () => titlesIn("Next from All Tracks");

/** A pointer at a height. jsdom has no layout, so every rect starts at 0. */
const at = (clientY: number) => ({
  pointerId: 1,
  isPrimary: true,
  button: 0,
  clientY,
});

/** Drags a row's top to `y` in the list, where rows are 44 px tall. */
function dragTo(title: string, y: number) {
  const grip = screen.getAllByRole("button", { name: `Move ${title}` })[0];
  fireEvent.pointerDown(grip, at(0));
  fireEvent.pointerMove(grip, at(y));
  fireEvent.pointerUp(grip, at(y));
}

async function choose(
  user: Awaited<ReturnType<typeof renderApp>>["user"],
  title: string,
  item: RegExp,
) {
  fireEvent.contextMenu(row(title));
  await user.click(screen.getByRole("menuitem", { name: item }));
}

describe("Queue panel", () => {
  it("shows what was queued from the menu and by key, then the list", async () => {
    const { user } = await renderApp();
    // First by artist, so the rest of the table follows it.
    await user.dblClick(row("Echo"));
    await choose(user, "Bravo", /^Add to Queue/);
    await choose(user, "Alpha", /^Play Next/);
    await user.click(row("Bravo"));
    await user.keyboard("q");
    await user.keyboard("{Shift>}q{/Shift}");
    const button = screen.getByRole("button", { name: "Queue, 4 tracks" });
    await user.click(button);
    expect(button).toHaveAttribute("aria-pressed", "true");
    expect(queuedTitles()).toEqual(["Bravo", "Alpha", "Bravo", "Bravo"]);
    expect(screen.getByText("Next from All Tracks")).toBeInTheDocument();
  });

  it("reorders, removes, plays, and clears", async () => {
    const { user } = await renderApp();
    await choose(user, "Alpha", /^Add to Queue/);
    await choose(user, "Bravo", /^Add to Queue/);
    await choose(user, "Alpha", /^Add to Queue/);
    await user.click(screen.getByRole("button", { name: /^Queue/ }));

    screen.getByRole("button", { name: "Move Bravo" }).focus();
    await user.keyboard("{ArrowUp}");
    expect(queuedTitles()).toEqual(["Bravo", "Alpha", "Alpha"]);

    await user.click(
      screen.getAllByRole("button", {
        name: "Remove Alpha",
      })[0],
    );
    expect(queuedTitles()).toEqual(["Bravo", "Alpha"]);

    await user.dblClick(
      within(screen.getByRole("list", { name: "Next in queue" })).getByRole(
        "button",
        { name: "Play Alpha" },
      ),
    );
    expect(usePlayer.getState().currentId).toBe(1);
    expect(queuedTitles()).toEqual(["Bravo"]);

    await user.click(screen.getByRole("button", { name: "Clear" }));
    expect(queuedTitles()).toEqual([]);
    expect(screen.getByText(/^The queue is empty/)).toBeInTheDocument();
  });

  it("reorders by dragging, and leaves the order alone if that is cancelled", async () => {
    const { user } = await renderApp();
    await choose(user, "Alpha", /^Add to Queue/);
    await choose(user, "Bravo", /^Add to Queue/);
    await user.click(screen.getByRole("button", { name: /^Queue/ }));
    const grip = screen.getByRole("button", { name: "Move Alpha" });
    fireEvent.pointerDown(grip, at(36));
    fireEvent.pointerMove(grip, at(120));
    fireEvent.pointerCancel(grip, at(120));
    expect(queuedTitles()).toEqual(["Alpha", "Bravo"]);
    dragTo("Alpha", 120);
    expect(queuedTitles()).toEqual(["Bravo", "Alpha"]);
  });

  it("drags any track, also between the queue and the list", async () => {
    const { user } = await renderApp();
    // By artist: Echo, Delta (missing, so not shown), Charlie, Bravo, Alpha.
    await user.dblClick(row("Echo"));
    await choose(user, "Echo", /^Add to Queue/);
    await user.click(screen.getByRole("button", { name: /^Queue/ }));
    expect(listTitles()).toEqual(["Charlie", "Bravo", "Alpha"]);

    // A heading, one queued row, then the list's heading: its rows are at 116.
    dragTo("Alpha", 120);
    expect(listTitles()).toEqual(["Alpha", "Charlie", "Bravo"]);
    dragTo("Alpha", 400);
    expect(listTitles()).toEqual(["Charlie", "Bravo", "Alpha"]);

    dragTo("Bravo", 0);
    expect(queuedTitles()).toEqual(["Bravo", "Echo"]);
    expect(listTitles()).toEqual(["Charlie", "Alpha"]);

    // With Echo taken out, the list's rows start at 116, and its second is at 160.
    dragTo("Echo", 160);
    expect(queuedTitles()).toEqual(["Bravo"]);
    expect(listTitles()).toEqual(["Charlie", "Echo", "Alpha"]);
  });

  it("moves any track by key, and keeps focus on it", async () => {
    const { user } = await renderApp();
    await user.dblClick(row("Echo"));
    await choose(user, "Echo", /^Add to Queue/);
    await user.click(screen.getByRole("button", { name: /^Queue/ }));
    const focused = () =>
      waitFor(() =>
        expect(
          screen.getByRole("button", { name: "Move Bravo" }),
        ).toHaveFocus(),
      );

    screen.getByRole("button", { name: "Move Bravo" }).focus();
    await user.keyboard("{ArrowUp}");
    expect(listTitles()).toEqual(["Bravo", "Charlie", "Alpha"]);
    await focused();
    await user.keyboard("{ArrowUp}");
    expect(queuedTitles()).toEqual(["Echo", "Bravo"]);
    await focused();
    await user.keyboard("{ArrowDown}");
    expect(queuedTitles()).toEqual(["Echo"]);
    expect(listTitles()).toEqual(["Bravo", "Charlie", "Alpha"]);
    await focused();

    // The last row has nowhere further to go.
    screen.getByRole("button", { name: "Move Alpha" }).focus();
    await user.keyboard("{ArrowDown}");
    expect(listTitles()).toEqual(["Bravo", "Charlie", "Alpha"]);
  });

  it("removes any track, by button or key", async () => {
    const { user } = await renderApp();
    await user.dblClick(row("Echo"));
    await user.click(screen.getByRole("button", { name: "Queue" }));
    await user.click(screen.getByRole("button", { name: "Remove Bravo" }));
    expect(listTitles()).toEqual(["Charlie", "Alpha"]);
    screen.getByRole("button", { name: "Move Charlie" }).focus();
    await user.keyboard("{Delete}");
    expect(listTitles()).toEqual(["Alpha"]);
    // The table still has them.
    expect(row("Bravo")).toBeInTheDocument();
    await user.keyboard("j");
    expect(usePlayer.getState().currentId).toBe(1);
  });

  it("makes way for Quick Double and closes on Back", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Queue" }));
    expect(
      screen.getByRole("complementary", { name: "Queue" }),
    ).toBeInTheDocument();
    act(() => setView("double"));
    expect(
      screen.queryByRole("complementary", { name: "Queue" }),
    ).not.toBeInTheDocument();
    act(() => setView("library"));
    act(() => {
      expect(handleAndroidBack()).toBe(true);
    });
    expect(useUi.getState().queueOpen).toBe(false);
    expect(useUi.getState().view).toBe("library");
    expect(useQueue.getState().entries).toEqual([]);
  });
});
