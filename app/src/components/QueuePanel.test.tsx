import { act, fireEvent, screen, within } from "@testing-library/react";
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

const queuedTitles = () => {
  const list = screen.queryByRole("list", { name: "Next in queue" });
  return list
    ? within(list)
        .getAllByRole("button", { name: /^Play / })
        .map((button) => button.getAttribute("aria-label")!.slice(5))
    : [];
};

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
        name: "Remove Alpha from the queue",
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
    // jsdom has no layout, so every rect starts at 0. Rows are 44 px tall.
    const at = (clientY: number) => ({
      pointerId: 1,
      isPrimary: true,
      button: 0,
      clientY,
    });
    fireEvent.pointerDown(grip, at(36));
    fireEvent.pointerMove(grip, at(120));
    fireEvent.pointerCancel(grip, at(120));
    expect(queuedTitles()).toEqual(["Alpha", "Bravo"]);
    fireEvent.pointerDown(grip, at(0));
    fireEvent.pointerMove(grip, at(120));
    fireEvent.pointerUp(grip, at(120));
    expect(queuedTitles()).toEqual(["Bravo", "Alpha"]);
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
