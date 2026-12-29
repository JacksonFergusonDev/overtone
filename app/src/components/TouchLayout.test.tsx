import { act, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PHONE_LAYOUT, TOUCH_ROWS } from "../hooks/useMediaQuery";
import { handleAndroidBack } from "../lib/androidBack";
import { playingTrackId, usePlayer } from "../store/player";
import { loadDoublePair } from "../store/quickDouble";
import { setView, useUi } from "../store/ui";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

/** An Android phone held upright. */
beforeEach(() => {
  resetBackend();
  resetStores();
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue(
    "Mozilla/5.0 (Linux; Android 15; Pixel 9)",
  );
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query === PHONE_LAYOUT || query === TOUCH_ROWS,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const rows = () =>
  within(screen.getByRole("grid", { name: "All Tracks" }))
    .getAllByRole("row")
    .filter((row) => row.dataset.id);

describe("Touch layout", () => {
  it("shows the artist under the title", async () => {
    await renderApp();
    const [first] = rows();
    const title = within(first).getAllByRole("gridcell")[1];
    expect(title.querySelector(".row-subtitle")?.textContent).toBeTruthy();
  });

  it("opens the long-press menu as a sheet that a tap outside closes", async () => {
    const { user } = await renderApp();
    const [first] = rows();
    fireEvent.contextMenu(first);
    const menu = screen.getByRole("menu", { name: "Context actions" });
    expect(menu).toHaveClass("sheet");
    const backdrop = document.querySelector<HTMLElement>(".sheet-backdrop");
    await user.click(backdrop!);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(playingTrackId(usePlayer.getState())).toBeNull();
  });

  it("spaces rows as far apart as they are tall", async () => {
    await renderApp();
    const [first, second] = rows();
    expect(first.style.transform).toBe("translateY(0px)");
    expect(second.style.transform).toBe("translateY(56px)");
    expect(first.parentElement?.style.getPropertyValue("--row-h")).toBe("56px");
  });

  it("plays a tapped track once and doesn't restart it", async () => {
    const { user } = await renderApp();
    const [first] = rows();
    const id = Number(first.dataset.id);
    await user.dblClick(first);
    expect(playingTrackId(usePlayer.getState())).toBe(id);
    expect(backend.playerLoad).toHaveBeenCalledOnce();
  });

  it("keeps the scrubber behind the compact player and collapses on Back", async () => {
    const { user } = await renderApp();
    await user.click(rows()[0]);
    const player = within(screen.getByLabelText("Player"));
    expect(player.queryByLabelText("Position")).toBeNull();
    await user.click(player.getByRole("button", { name: /Pause/ }));
    expect(usePlayer.getState().playing).toBe(false);
    await user.click(player.getByLabelText("Expand player"));
    expect(screen.getByLabelText("Position")).toBeVisible();
    expect(screen.getByLabelText("Volume")).toBeVisible();
    act(() => {
      expect(handleAndroidBack()).toBe(true);
    });
    expect(screen.getByLabelText("Expand player")).toBeVisible();
    expect(screen.queryByLabelText("Position")).toBeNull();
  });

  it("skips in either direction without opening the player on swipe", async () => {
    const { user } = await renderApp();
    // Delta is missing, so transport skips it.
    const [first, , second] = rows();
    await user.click(first);
    const pill = screen.getByLabelText("Expand player");
    const swipe = (x: number, y: number) => {
      fireEvent.pointerDown(pill, {
        pointerId: 1,
        isPrimary: true,
        button: 0,
        clientX: 120,
        clientY: 120,
      });
      fireEvent.pointerUp(pill, {
        pointerId: 1,
        clientX: 120 + x,
        clientY: 120 + y,
      });
      fireEvent.click(pill, { detail: 1 });
    };
    swipe(-90, 2);
    expect(playingTrackId(usePlayer.getState())).toBe(
      Number(second.dataset.id),
    );
    swipe(65, 95);
    expect(playingTrackId(usePlayer.getState())).toBe(
      Number(second.dataset.id),
    );
    swipe(80, 5);
    expect(playingTrackId(usePlayer.getState())).toBe(Number(first.dataset.id));
    expect(useUi.getState().playerExpanded).toBe(false);
  });

  it("selects several tracks from the long-press menu", async () => {
    const { user } = await renderApp();
    const [first, second] = rows();
    fireEvent.contextMenu(first);
    await user.click(screen.getByRole("menuitem", { name: "Select Several…" }));
    await user.click(second);
    expect(useUi.getState().tables.library.selection.selected.size).toBe(2);
    expect(playingTrackId(usePlayer.getState())).toBeNull();
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(useUi.getState().selecting).toBeNull();
  });

  it("opens a dedicated Vibes page and returns to it from a filtered library", async () => {
    const { user } = await renderApp({ startAtHome: true });
    const toggle = screen.getByRole("button", { name: "Vibes" });
    expect(toggle).toHaveAttribute("aria-current", "page");
    const tree = screen.getByRole("list", { name: "Vibes" });
    const vibe = tree.querySelector<HTMLElement>(".vibe-button");
    await user.click(vibe!);
    expect(useUi.getState().vibeFilter).not.toBeNull();
    expect(screen.queryByRole("list", { name: "Vibes" })).toBeNull();
    expect(toggle).toHaveAttribute("aria-current", "page");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(toggle);
    expect(useUi.getState().view).toBe("library");
    expect(useUi.getState().vibeFilter).not.toBeNull();
    act(() => {
      handleAndroidBack();
    });
    expect(screen.getByRole("list", { name: "Vibes" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: /^All Tracks/ }));
    expect(toggle).toHaveAttribute("aria-current", "page");
    expect(useUi.getState().vibeFilter).toBeNull();
  });

  it("shows the review queue instead of covering it, and hides desktop views", async () => {
    const { user } = await renderApp();
    expect(
      screen.queryByRole("button", { name: "Sync" }),
    ).not.toBeInTheDocument();
    const nav = within(screen.getByRole("navigation", { name: "Main" }));
    expect(
      nav
        .getAllByRole("button")
        .map((button) => button.querySelector(".nav-label")?.textContent),
    ).toEqual(["Vibes", "Sets", "Double", "Tools", "Settings"]);
    await user.click(nav.getByRole("button", { name: "Tools" }));
    expect(screen.getByRole("button", { name: "Check" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Needs review/ }));
    expect(useUi.getState().inspectorOpen).toBe(false);
    act(() => {
      fireEvent.keyDown(document.body, {
        key: "3",
        code: "Digit3",
        ctrlKey: true,
      });
    });
    expect(useUi.getState().view).toBe("review");
    act(() => {
      handleAndroidBack();
    });
    expect(useUi.getState().view).toBe("tools");
  });
});

describe("Quick Double on a phone", () => {
  it("folds the controls into a sheet that starts collapsed", async () => {
    const { user } = await renderApp();
    act(() => setView("double"));
    await act(() => loadDoublePair(1, 2));

    const sheet = screen.getByRole("region", {
      name: "Quick Double controls sheet",
    });
    const toggle = within(sheet).getByRole("button", { name: /×/ });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    // Collapsed, the candidates have the screen and the controls are hidden.
    expect(
      screen.getByRole("region", { name: "Compatible Deck B candidates" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("toolbar", { name: "Quick Double controls" }),
    ).not.toBeInTheDocument();
    expect(
      within(sheet).getByRole("button", { name: "Pause Quick Double" }),
    ).toBeInTheDocument();

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(
      screen.getByRole("toolbar", { name: "Quick Double controls" }),
    ).toBeInTheDocument();
    expect(
      within(sheet).getByRole("region", { name: "Deck B" }),
    ).toBeInTheDocument();

    // Back collapses the sheet before leaving Quick Double.
    act(() => {
      expect(handleAndroidBack()).toBe(true);
    });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(useUi.getState().view).toBe("double");
  });
});
