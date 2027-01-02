import { act, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DeckLayout } from "../../bindings/DeckLayout";
import { useQuickDouble } from "../../store/quickDouble";
import { closeModal, openModal, setView } from "../../store/ui";
import { backend, resetBackend } from "../../test/backendMock";
import { renderApp, resetStores } from "../../test/render";

vi.mock("../../lib/backend", () => import("../../test/backendMock"));

const rect = { x: 10, y: 20, width: 100, height: 20 };
const layout: DeckLayout = {
  panels: [],
  margins: [],
  controls: [
    { id: { deck: "a", control: "platter" }, rect, label: rect },
    { id: { deck: "a", control: "high" }, rect, label: rect },
    { id: { deck: "b", control: "reverb" }, rect, label: rect },
    { id: { deck: "b", control: "fader" }, rect, label: null },
  ],
};

beforeEach(() => {
  resetBackend();
  resetStores();
  backend.deckLayout.mockResolvedValue(layout);
  // jsdom lays nothing out, and the deck is only drawn where it has room.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
    new DOMRect(200, 300, 640, 280),
  );
});

afterEach(() => {
  vi.restoreAllMocks();
});

async function openDouble() {
  const app = await renderApp();
  await app.user.click(screen.getByRole("row", { name: /Alpha/ }));
  await app.user.keyboard("d");
  await screen.findByText(/Match 91/);
  return app;
}

/** Answers media queries as a window of this height would. */
function windowHeight(height: number) {
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query) =>
      ({
        matches: [...query.matchAll(/max-height: (\d+)px/g)].some(
          ([, most]) => height <= Number(most),
        ),
        addEventListener: () => undefined,
        removeEventListener: () => undefined,
      }) as unknown as MediaQueryList,
  );
}

const window_ = () =>
  document.documentElement.classList.contains("native-deck");

describe("the deck view", () => {
  it("takes the candidate list's place, with its labels, and gives it back", async () => {
    const { user } = await openDouble();
    const toggle = screen.getByRole("button", { name: "Deck" });
    const list = () => document.querySelector(".qd-candidates")!.parentElement!;
    expect(list()).not.toHaveAttribute("hidden");

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("img", { name: /^Deck view/ })).toBeInTheDocument();
    expect(list()).toHaveAttribute("hidden");
    await waitFor(() => expect(window_()).toBe(true));
    expect(backend.showDeck).toHaveBeenCalledWith(
      expect.objectContaining({ width: 640, height: 280 }),
      expect.objectContaining({ deck_a: [244, 114, 182] }),
      false,
      true,
    );
    expect(await screen.findByText("Reverb")).toHaveStyle({ left: "10px" });
    expect(screen.getByText("Hi")).toBeInTheDocument();
    expect(
      screen.getByText("A", { selector: ".qd-deck-label" }),
    ).toBeInTheDocument();
    // Asked once for a size, not every frame.
    expect(backend.deckLayout).toHaveBeenCalledTimes(1);
    expect(backend.deckLayout).toHaveBeenCalledWith(640, 280, true);
    // Still: nothing is measured or sent again while the page is.
    expect(backend.moveDeck).not.toHaveBeenCalled();

    await user.keyboard("v");
    expect(screen.queryByRole("img", { name: /^Deck view/ })).toBeNull();
    expect(list()).not.toHaveAttribute("hidden");
    expect(window_()).toBe(false);
    await waitFor(() => expect(backend.hideDeck).toHaveBeenCalled());
  });

  it("hides for another view or a dialog and comes back", async () => {
    const { user } = await openDouble();
    await user.keyboard("v");
    await waitFor(() => expect(window_()).toBe(true));

    for (const [away, back] of [
      [() => setView("library"), () => setView("double")],
      [() => openModal("shortcuts"), () => closeModal()],
    ]) {
      backend.showDeck.mockClear();
      act(away);
      expect(window_()).toBe(false);
      act(back);
      await waitFor(() => expect(window_()).toBe(true));
      expect(backend.showDeck).toHaveBeenCalledTimes(1);
    }
    expect(useQuickDouble.getState().deckOpen).toBe(true);
  });

  it("says why it can't be drawn and brings the list back", async () => {
    const { user } = await openDouble();
    backend.showDeck.mockRejectedValueOnce(new Error("no GPU"));
    await user.keyboard("v");

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Couldn't draw the deck view: no GPU",
    );
    expect(
      document.querySelector(".qd-candidates")!.parentElement,
    ).not.toHaveAttribute("hidden");
    expect(window_()).toBe(false);

    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(window_()).toBe(true));
  });

  it("folds up around the deck in a short window, losing no control", async () => {
    windowHeight(560);
    const { user } = await openDouble();
    const preset = () =>
      screen.queryByRole("combobox", { name: "Transition preset" });
    // Closed, nothing changes.
    expect(preset()).toBeNull();
    expect(screen.getByRole("button", { name: "-5ms" })).toBeInTheDocument();

    const toggle = screen.getByRole("button", { name: "Deck" });
    toggle.focus();
    await user.keyboard("{Enter}");
    expect(toggle).toHaveFocus();
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    expect(preset()).not.toBeNull();
    for (const name of ["-5ms", "Vocal Duck", "Bass", "Solo", "Master Tempo"]) {
      expect(screen.queryByRole("button", { name })).toBeNull();
    }

    await user.selectOptions(preset()!, "eq_blend");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({
        transition: expect.objectContaining({ preset: "eq_blend" }),
      }),
    );

    const tune = screen.getByRole("button", { name: /Tune/ });
    await user.click(tune);
    // Tune names the whole drawer, not only its fine-tune part.
    const drawer = document.getElementById(
      tune.getAttribute("aria-controls")!,
    )!;
    expect(
      within(drawer).getByRole("button", { name: "-5ms" }),
    ).toBeInTheDocument();
    for (const name of [
      "-5ms",
      "+4b",
      "Vocal Duck",
      "Master Tempo",
      "32b window",
    ]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
    expect(screen.getByRole("button", { name: /Swap A/ })).toBeInTheDocument();
    for (const side of ["A", "B"]) {
      const deck = screen.getByRole("group", { name: `Deck ${side} settings` });
      expect(
        within(deck).getByRole("combobox", { name: `Deck ${side} anchor` }),
      ).toBeInTheDocument();
      expect(
        within(deck).getByRole("button", { name: "Solo" }),
      ).toBeInTheDocument();
    }
  });

  it("keeps the full layout in a tall window", async () => {
    windowHeight(1200);
    const { user } = await openDouble();
    await user.keyboard("v");
    expect(screen.getByRole("img", { name: /^Deck view/ })).toBeInTheDocument();
    expect(
      screen.queryByRole("combobox", { name: "Transition preset" }),
    ).toBeNull();
    expect(screen.getByRole("button", { name: "-5ms" })).toBeInTheDocument();
  });
});
