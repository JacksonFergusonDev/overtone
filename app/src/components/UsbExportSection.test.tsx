import { screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PlayerExportPlan, PlayerProfile, UsbProfile } from "../lib/types";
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

  it("previews the saved profile selection and submits the checked plan", async () => {
    const profile: UsbProfile = {
      name: "Booth",
      folder: "/Volumes/USB/Set",
      players: ["cdj-2000nxs"],
      recursive: true,
      layout: "vibe_folders",
      playlist: true,
      device_library: false,
    };
    const { user, usb } = await openUsbCard();
    backend.usbProfiles.mockResolvedValue([profile]);
    backend.previewUsbExport.mockResolvedValue({
      folder: profile.folder,
      volume: null,
      entries: [
        {
          track_id: 1,
          source: "/music/Alpha.flac",
          path: "Dubs/Deep/Alpha.aiff",
          action: "add",
          message: "",
        },
        {
          track_id: 2,
          source: "/music/Missing.flac",
          path: null,
          action: "missing",
          message: "The source file is missing.",
        },
      ],
      playlist: {
        track_id: null,
        source: "Dubs",
        path: "Dubs.m3u8",
        action: "add",
        message: "",
      },
      device_library: null,
      anlz_count: 0,
      problems: [],
      notes: [],
      retained: 0,
      estimated_bytes: 12e6,
      estimated_seconds: 4,
      token: "reviewed-plan",
    });
    backend.runUsbExport.mockResolvedValue({
      tracks: { exported: [], failures: [], skipped: [], cancelled: true },
      unchanged: 0,
      playlist_written: false,
      playlist_error: null,
      device_library_written: false,
      anlz_written: 0,
      device_library_error: null,
    });
    await user.click(within(usb).getByRole("button", { name: "Use profile" }));
    await within(usb).findByRole("option", { name: "Booth" });
    await user.selectOptions(
      within(usb).getByRole("combobox", { name: "Saved USB profile" }),
      "Booth",
    );
    await user.selectOptions(
      within(usb).getByRole("combobox", { name: "Vibe for profile export" }),
      "1",
    );
    const check = within(usb).getByRole("button", { name: "Check changes" });
    const exportButton = within(usb).getByRole("button", {
      name: "Export changes",
    });
    await user.click(check);

    const selection = { vibe_id: 1, track_ids: [] };
    expect(backend.previewUsbExport).toHaveBeenCalledWith(profile, selection);
    expect(await within(usb).findByText("Dubs/Deep/Alpha.aiff")).toBeVisible();
    expect(within(usb).getByText("Dubs.m3u8")).toBeVisible();
    expect(within(usb).getByText("Missing.flac")).toBeVisible();
    expect(exportButton).toBeEnabled();

    await user.click(
      within(usb).getByRole("checkbox", { name: "Include nested vibes" }),
    );
    expect(exportButton).toBeDisabled();
    await user.click(
      within(usb).getByRole("checkbox", { name: "Include nested vibes" }),
    );
    await user.click(check);
    await user.click(exportButton);
    const dialog = await screen.findByRole("alertdialog");
    await user.click(within(dialog).getByRole("button", { name: "Export" }));

    expect(backend.runUsbExport).toHaveBeenCalledWith(
      profile,
      selection,
      "reviewed-plan",
      expect.any(Function),
    );
    expect(
      await within(usb).findByText("Check again to resume the export."),
    ).toBeVisible();
  });

  it("toggles CDJ Device Library and shows export.pdb in the preview", async () => {
    const profile: UsbProfile = {
      name: "CDJ Stick",
      folder: "/Volumes/USB",
      players: ["cdj-3000"],
      recursive: true,
      layout: "vibe_folders",
      playlist: false,
      device_library: true,
    };
    const { user, usb } = await openUsbCard();
    backend.usbProfiles.mockResolvedValue([profile]);
    backend.previewUsbExport.mockResolvedValue({
      folder: profile.folder,
      volume: null,
      entries: [
        {
          track_id: 1,
          source: "/music/Alpha.flac",
          path: "Dubs/Alpha.flac",
          action: "unchanged",
          message: "",
        },
      ],
      playlist: null,
      device_library: {
        track_id: null,
        source: "Rekordbox Device Library",
        path: "PIONEER/rekordbox/export.pdb",
        action: "add",
        message:
          "Rekordbox Device Library for 1 tracks (2 analysis files to write).",
      },
      anlz_count: 2,
      problems: [],
      notes: [],
      retained: 0,
      estimated_bytes: 120_000,
      estimated_seconds: 1,
      token: "dl-plan",
    });
    await user.click(within(usb).getByRole("button", { name: "Use profile" }));
    await within(usb).findByRole("option", { name: "CDJ Stick" });
    await user.selectOptions(
      within(usb).getByRole("combobox", { name: "Saved USB profile" }),
      "CDJ Stick",
    );
    expect(
      within(usb).getByRole("checkbox", { name: "Write CDJ Device Library" }),
    ).toBeChecked();
    await user.selectOptions(
      within(usb).getByRole("combobox", { name: "Vibe for profile export" }),
      "1",
    );
    await user.click(
      within(usb).getByRole("button", { name: "Check changes" }),
    );
    expect(
      await within(usb).findByText("PIONEER/rekordbox/export.pdb"),
    ).toBeVisible();
    expect(
      within(usb).getByRole("button", { name: "Export changes" }),
    ).toBeEnabled();
  });
});
