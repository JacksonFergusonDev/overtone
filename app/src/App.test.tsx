import { render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import webMark from "../public/overtone.svg?raw";
import packagedMark from "../src-tauri/icons/source/icon.svg?raw";
import App from "./App";
import { backend, resetBackend } from "./test/backendMock";
import { renderApp, resetStores } from "./test/render";

vi.mock("./lib/backend", () => import("./test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

describe("App", () => {
  it("loads status, tracks, and vibes once, in parallel", async () => {
    const { user } = await renderApp({ startAtHome: true });
    expect(backend.appStatus).toHaveBeenCalledTimes(1);
    expect(backend.listTracks).toHaveBeenCalledTimes(1);
    expect(backend.listVibes).toHaveBeenCalledTimes(1);
    const nav = screen.getByRole("navigation", { name: "Main" });
    // Five fixture tracks; two flagged and unreviewed.
    expect(screen.getByRole("heading", { name: "Vibes" })).toBeVisible();
    const allTracks = within(nav).getByRole("button", {
      name: /^All Tracks\s*5$/,
    });
    expect(
      within(nav).getByRole("button", { name: /^Needs review\s*2$/ }),
    ).toBeInTheDocument();
    expect(
      within(nav).getByRole("button", { name: /^Deep/ }),
    ).toBeInTheDocument();
    await user.click(within(nav).getByRole("button", { name: /^Deep/ }));
    expect(screen.getByRole("heading", { name: /Deep/ })).toBeVisible();
    await user.click(allTracks);
    expect(screen.getByRole("row", { name: /Alpha/ })).toBeInTheDocument();
  });

  it("shows the library path and version in Settings", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(await screen.findByText("0.1.0")).toBeInTheDocument();
    expect(screen.getByText("/tmp/library.sqlite")).toBeInTheDocument();
  });

  it("shows a single full-window error when the library can't open", async () => {
    backend.appStatus.mockRejectedValueOnce({
      code: "schema_too_new",
      message: "this library was created by a newer version of Overtone",
    });
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn't open your library:");
    expect(alert).toHaveTextContent("created by a newer version");
    expect(screen.queryByRole("navigation")).not.toBeInTheDocument();
  });

  it("keeps web and packaged brand assets identical", () => {
    expect(webMark).toBe(packagedMark);
  });
});

it("lists duplicate evidence and plays either file", async () => {
  const { user } = await renderApp();
  backend.findDuplicates.mockResolvedValueOnce({
    pairs: [{ first: 1, second: 2, kind: "possible_extended_edit" }],
    failed: [],
    compared: 1,
    cancelled: false,
  });
  await user.click(screen.getByRole("button", { name: "Duplicates" }));
  await user.click(screen.getByRole("button", { name: "Find matches" }));
  expect(backend.findDuplicates).toHaveBeenCalledWith(
    false,
    expect.any(Function),
  );
  const result = await screen.findByRole("heading", {
    name: "Possible extended edit",
  });
  const pair = within(result.closest("article")!);
  await user.click(pair.getByRole("button", { name: "Play Alpha" }));
  expect(backend.playerLoad).toHaveBeenCalledWith(1, true);
  expect(pair.getAllByRole("button", { name: /^Play / })).toHaveLength(2);
});

it("stops a running duplicate search", async () => {
  const { user } = await renderApp();
  let finish: (report: unknown) => void = () => {};
  backend.findDuplicates.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  await user.click(screen.getByRole("button", { name: "Duplicates" }));
  await user.click(screen.getByRole("button", { name: "Find matches" }));
  await user.click(screen.getByRole("button", { name: "Stop" }));
  expect(backend.cancelAudit).toHaveBeenCalled();
  finish({ pairs: [], failed: [], compared: 0, cancelled: true });
  expect(await screen.findByText(/The search was stopped/)).toBeInTheDocument();
});
