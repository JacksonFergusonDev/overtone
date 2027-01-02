import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockSetSheets } from "../dev/mockSetSheets";
import { PHONE_LAYOUT } from "../hooks/useMediaQuery";
import { handleAndroidBack } from "../lib/androidBack";
import { useUi } from "../store/ui";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue(
    "Mozilla/5.0 (Linux; Android 15; Pixel 9)",
  );
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query === PHONE_LAYOUT,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function openPlanned() {
  const { user } = await renderApp({ startAtHome: true });
  const nav = screen.getByRole("navigation", { name: "Main" });
  await user.click(within(nav).getByRole("button", { name: "Sets" }));
  await user.click(screen.getByRole("button", { name: "Planned" }));
  const view = screen.getByRole("region", { name: "Planned sets" });
  return { user, nav, view };
}

describe("Planned sets on a phone", () => {
  it("shows a set in order, with nothing to edit", async () => {
    vi.spyOn(backend, "companionSetSheets").mockResolvedValue([
      mockSetSheets("Studio Mac"),
    ]);
    const { user, nav, view } = await openPlanned();
    expect(within(nav).getByRole("button", { name: "Sets" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    await user.click(
      within(view).getByRole("button", { name: /Friday warehouse/ }),
    );

    expect(view).toHaveTextContent("2 of 5 mixes practiced");
    const block = within(view).getByRole("region", { name: "Double drops" });
    expect(
      within(block)
        .getAllByRole("listitem")
        .map((row) => row.querySelector("strong")?.textContent),
    ).toEqual([
      "Redline",
      "Anvil (Night Shift Remix of the Original Extended Mix)",
      "Undertow",
    ]);
    const [redline, , undertow] = within(block).getAllByRole("listitem");
    expect(redline).toHaveTextContent("Line up Drop 2 2:38 with Drop 1 0:50");
    expect(redline).toHaveTextContent("Double Drop");
    expect(redline).toHaveTextContent("Practiced");
    expect(undertow).toHaveTextContent("Tempo 24% apart");
    expect(within(view).queryByRole("textbox")).not.toBeInTheDocument();
    expect(within(view).queryByRole("combobox")).not.toBeInTheDocument();
  });

  it("goes back to the list, then leaves", async () => {
    vi.spyOn(backend, "companionSetSheets").mockResolvedValue([
      mockSetSheets("Studio Mac"),
    ]);
    const { user, view } = await openPlanned();
    await user.click(within(view).getByRole("button", { name: /Radio hour/ }));
    expect(
      within(view).getByRole("heading", { name: "Radio hour" }),
    ).toBeVisible();
    expect(handleAndroidBack()).toBe(true);
    await waitFor(() =>
      expect(
        within(view).getByRole("button", { name: /Radio hour/ }),
      ).toBeVisible(),
    );
    expect(useUi.getState().view).toBe("planned");
    handleAndroidBack();
    expect(useUi.getState().view).toBe("vibes");
  });

  it("gets sets with a sync, and points to pairing until then", async () => {
    const { view, user } = await openPlanned();
    expect(
      within(view).getByRole("button", { name: "Pair with your computer" }),
    ).toBeVisible();
    const host = { host_id: "mac", name: "Studio Mac" };
    vi.spyOn(backend, "companionStatus").mockResolvedValue({
      hosts: [{ host }],
    } as never);
    const sync = vi.spyOn(backend, "companionSync");
    vi.spyOn(backend, "companionSetSheets").mockResolvedValue([
      mockSetSheets("Studio Mac"),
    ]);
    await user.click(within(view).getByRole("button", { name: "Sync" }));
    expect(
      await within(view).findByRole("button", { name: /Friday warehouse/ }),
    ).toBeVisible();
    expect(sync).toHaveBeenCalledWith("mac");
  });
});
