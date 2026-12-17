import { act, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PHONE_LAYOUT } from "../hooks/useMediaQuery";
import { handleAndroidBack } from "../lib/androidBack";
import { EXPLANATIONS, type Explanation } from "../lib/explanations";
import { closeInfo, useInfo } from "../store/info";
import { setView } from "../store/ui";
import type { VisualizerScene } from "../store/visualizer";
import { resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

afterEach(() => {
  act(() => closeInfo());
  vi.unstubAllGlobals();
});

describe("InfoButton", () => {
  it("opens an explanation beside the feature and closes it with Escape", async () => {
    const { user } = await renderApp();
    act(() => setView("duplicates"));
    const button = screen.getByRole("button", {
      name: "How duplicates are found",
    });
    expect(button).toHaveAttribute("aria-expanded", "false");
    // The heading keeps its own name.
    expect(
      screen.getByRole("heading", { name: "Duplicates" }),
    ).toBeInTheDocument();

    await user.click(button);
    const dialog = screen.getByRole("dialog", {
      name: "How duplicates are found",
    });
    expect(button).toHaveAttribute("aria-expanded", "true");
    expect(dialog).toHaveFocus();
    expect(dialog).not.toHaveClass("sheet");
    expect(within(dialog).getByText(/only reads your files/)).toBeVisible();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(button).toHaveFocus();
    // Escape closed the explanation, not the view.
    expect(
      screen.getByRole("heading", { name: "Duplicates" }),
    ).toBeInTheDocument();
  });

  it("toggles from its button and closes on a click elsewhere", async () => {
    const { user } = await renderApp();
    act(() => setView("sync"));
    const serato = screen.getByRole("button", {
      name: "How Serato sync works",
    });
    await user.click(serato);
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    await user.click(serato);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: "How Traktor sync works" }),
    );
    expect(
      screen.getByRole("dialog", { name: "How Traktor sync works" }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("heading", { name: "Sync" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("explains the selected visualizer", async () => {
    const { user } = await renderApp();
    act(() => setView("visualizer"));
    await user.click(screen.getByRole("button", { name: "Black Hole" }));
    await user.click(
      screen.getByRole("button", { name: "How Black Hole works" }),
    );
    const dialog = screen.getByRole("dialog", { name: "How Black Hole works" });
    expect(within(dialog).getByText("Drop")).toBeInTheDocument();
  });

  it("opens as a sheet on a phone, and back closes it", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query === PHONE_LAYOUT,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
    }));
    const { user } = await renderApp();
    act(() => setView("sync"));
    await user.click(
      screen.getByRole("button", { name: "How Rekordbox My Tags sync works" }),
    );
    expect(screen.getByRole("dialog")).toHaveClass("sheet");
    act(() => {
      expect(handleAndroidBack()).toBe(true);
    });
    expect(useInfo.getState().topic).toBeNull();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});

describe("explanations", () => {
  const all: [string, Explanation][] = Object.entries(EXPLANATIONS);

  it("each has a title and text, and follows the writing conventions", () => {
    for (const [topic, explanation] of all) {
      expect(explanation.title, topic).not.toBe("");
      expect(explanation.intro.length, topic).toBeGreaterThan(0);
      const text = [
        explanation.title,
        ...explanation.intro,
        ...(explanation.outro ?? []),
        ...(explanation.list ?? []).flatMap((l) => [l.label, l.text]),
      ].join(" ");
      expect(text, topic).not.toContain("—");
    }
  });

  it("covers every visualizer", () => {
    const scenes: VisualizerScene[] = [
      "pulsar",
      "blackHole",
      "particles",
      "ink",
      "fractal",
      "oscilloscope",
      "subwoofer",
      "speakerXray",
      "fractalJulia",
    ];
    for (const scene of scenes) {
      expect(EXPLANATIONS[`visualizer.${scene}`], scene).toBeDefined();
    }
  });
});
