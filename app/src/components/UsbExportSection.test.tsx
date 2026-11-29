import { screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PlayerExportPlan, PlayerProfile } from "../lib/types";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(async () => "/Volumes/USB/Set"),
}));

beforeEach(() => {
  resetBackend();
  resetStores();
});

const PROFILES: PlayerProfile[] = [
  {
    player: "cdj-3000",
    id: "cdj-3000",
    name: "CDJ-3000",
    flac_alac: true,
    hi_res: true,
    hfs_plus: true,
    manual: "https://example.invalid/3000",
  },
  {
    player: "cdj-2000nxs",
    id: "cdj-2000nxs",
    name: "CDJ-2000NXS",
    flac_alac: false,
    hi_res: false,
    hfs_plus: true,
    manual: "https://example.invalid/nxs",
  },
];

function plan(overrides: Partial<PlayerExportPlan> = {}): PlayerExportPlan {
  return {
    players: ["cdj-2000nxs"],
    folder: "/Volumes/USB/Set",
    volume: {
      mount_point: "/Volumes/USB",
      file_system: "fat",
      available_bytes: 16e9,
      external: true,
      depth: 1,
      existing_files: 0,
    },
    problems: [],
    notes: ["Files on the stick are browsed by folder."],
    tracks: [
      {
        track_id: 1,
        path: "/music/Alpha.flac",
        action: {
          kind: "convert",
          settings: {
            format: "aiff",
            bitrate_kbps: null,
            sample_rate_hz: 44_100,
            bit_depth: 16,
          },
        },
        reasons: ["These players don't read FLAC."],
        warnings: [],
        estimated_bytes: 50e6,
      },
    ],
    copy_count: 0,
    convert_count: 1,
    skip_count: 0,
    estimated_bytes: 50e6,
    ...overrides,
  };
}

async function openUsbCard() {
  backend.djAppsRunning.mockResolvedValue({
    serato: false,
    rekordbox: false,
    traktor: false,
  });
  backend.playerProfiles.mockResolvedValue(PROFILES);
  const app = await renderApp();
  await app.user.click(screen.getByRole("button", { name: "Sync" }));
  const usb = screen.getByRole("region", { name: "USB stick" });
  await within(usb).findByRole("checkbox", { name: "CDJ-2000NXS" });
  return { ...app, usb };
}

describe("USB stick export", () => {
  it("checks a vibe against the chosen players before exporting", async () => {
    const { user, usb } = await openUsbCard();
    const check = within(usb).getByRole("button", { name: "Check" });
    const exportButton = within(usb).getByRole("button", { name: "Export" });
    expect(check).toBeDisabled();

    await user.selectOptions(
      within(usb).getByRole("combobox", { name: "Vibe to export" }),
      "1",
    );
    await user.click(
      within(usb).getByRole("checkbox", { name: "CDJ-2000NXS" }),
    );
    await user.click(
      within(usb).getByRole("button", { name: "Choose folder…" }),
    );
    backend.planPlayerExport.mockResolvedValue(plan());
    await user.click(check);

    expect(backend.planPlayerExport).toHaveBeenCalledWith(
      [1],
      "/Volumes/USB/Set",
      ["cdj-2000nxs"],
    );
    expect(
      await within(usb).findByText("These players don't read FLAC."),
    ).toBeInTheDocument();
    expect(within(usb).getByText("AIFF 16-bit 44.1 kHz")).toBeInTheDocument();
    expect(exportButton).toBeEnabled();

    // Changing the players makes the check stale.
    await user.click(within(usb).getByRole("checkbox", { name: "CDJ-3000" }));
    expect(
      within(usb).queryByText("These players don't read FLAC."),
    ).not.toBeInTheDocument();
    expect(exportButton).toBeDisabled();
  });

  it("won't export when the drive has a problem", async () => {
    const { user, usb } = await openUsbCard();
    await user.selectOptions(
      within(usb).getByRole("combobox", { name: "Vibe to export" }),
      "1",
    );
    await user.click(
      within(usb).getByRole("checkbox", { name: "CDJ-2000NXS" }),
    );
    await user.click(
      within(usb).getByRole("button", { name: "Choose folder…" }),
    );
    backend.planPlayerExport.mockResolvedValue(
      plan({ problems: ["This drive is formatted as exFAT."] }),
    );
    await user.click(within(usb).getByRole("button", { name: "Check" }));
    expect(await within(usb).findByRole("alert")).toHaveTextContent(
      "This drive is formatted as exFAT.",
    );
    expect(within(usb).getByRole("button", { name: "Export" })).toBeDisabled();
  });
});
