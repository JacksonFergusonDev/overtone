import { fireEvent, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";
import { useVisualizer } from "../store/visualizer";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

async function openVisualizer() {
  const app = await renderApp();
  await app.user.click(
    screen.getByRole("button", { name: "Open 3D Visualizer" }),
  );
  return app;
}

describe("Visualizer fullscreen and controls", () => {
  it("fills the window with F and returns with Esc", async () => {
    const { user, container } = await openVisualizer();
    const shell = container.querySelector(".app");
    await user.keyboard("f");
    expect(useVisualizer.getState().fullscreen).toBe(true);
    expect(shell).toHaveClass("immersive");
    expect(
      screen.getByRole("button", { name: "Exit fullscreen" }),
    ).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(shell).not.toHaveClass("immersive");
  });

  it("toggles fullscreen on canvas double-click while ignoring controls", async () => {
    const { container } = await openVisualizer();
    const shell = container.querySelector(".app");
    const canvas = container.querySelector(".visualizer-canvas") as HTMLElement;

    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(shell).not.toHaveClass("immersive");

    // Double-clicking a scene button does not toggle fullscreen.
    fireEvent.doubleClick(screen.getByRole("button", { name: "Tunnel" }));
    expect(useVisualizer.getState().fullscreen).toBe(false);

    // Double-clicking the canvas enters fullscreen.
    fireEvent.doubleClick(canvas);
    expect(useVisualizer.getState().fullscreen).toBe(true);
    expect(shell).toHaveClass("immersive");

    // Double-clicking the canvas again exits fullscreen.
    fireEvent.doubleClick(canvas);
    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(shell).not.toHaveClass("immersive");
  });

  it("leaves fullscreen when you switch to another view", async () => {
    const { user, container } = await openVisualizer();
    await user.click(screen.getByRole("button", { name: "Fullscreen" }));
    expect(container.querySelector(".app")).toHaveClass("immersive");
    await user.click(screen.getByRole("button", { name: /^Library/ }));
    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(container.querySelector(".app")).not.toHaveClass("immersive");
  });

  it("steps through scenes with [ and ] and toggles Shuffle with S", async () => {
    const { user } = await openVisualizer();
    expect(useVisualizer.getState().scene).toBe("nebula");
    await user.keyboard("]");
    expect(useVisualizer.getState().scene).toBe("tunnel");
    // "[[" is how user-event types one "[".
    await user.keyboard("[[[[");
    expect(useVisualizer.getState().scene).toBe("cathedral");
    await user.keyboard("s");
    expect(useVisualizer.getState().scene).toBe("shuffle");
    expect(screen.getByRole("button", { name: "Shuffle" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await user.keyboard("s");
    expect(useVisualizer.getState().scene).not.toBe("shuffle");
  });

  it("ignores the Visualizer keys in other views", async () => {
    const { user } = await renderApp();
    await user.keyboard("f]");
    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(useVisualizer.getState().scene).toBe("nebula");
  });

  it("selects the Speaker and Cathedral scenes from the scene controls", async () => {
    const { user } = await openVisualizer();
    const speaker = screen.getByRole("button", { name: "Speaker" });
    expect(speaker).toHaveAttribute("aria-pressed", "false");
    await user.click(speaker);
    expect(useVisualizer.getState().scene).toBe("subwoofer");
    expect(speaker).toHaveAttribute("aria-pressed", "true");

    const cathedral = screen.getByRole("button", { name: "Cathedral" });
    expect(cathedral).toHaveAttribute("aria-pressed", "false");
    await user.click(cathedral);
    expect(useVisualizer.getState().scene).toBe("cathedral");
    expect(cathedral).toHaveAttribute("aria-pressed", "true");
  });
});
