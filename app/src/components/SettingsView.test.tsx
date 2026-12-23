import { act, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AuditReport, ScanProgress, ScanReport } from "../lib/types";
import { backend, resetBackend } from "../test/backendMock";
import { useJobs } from "../store/jobs";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(async () => "/Volumes/Music"),
}));

beforeEach(() => {
  resetBackend();
  resetStores();
});

describe("Settings view", () => {
  it("streams scan progress, then reloads the tracks", async () => {
    let report: (value: ScanReport) => void = () => {};
    let progress: (value: ScanProgress) => void = () => {};
    backend.scanLibrary.mockImplementation(
      (_refresh: boolean, onProgress: typeof progress) => {
        progress = onProgress;
        return new Promise<ScanReport>((resolve) => {
          report = resolve;
        });
      },
    );
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const scan = screen.getByRole("region", { name: "Scan" });
    await user.click(
      within(scan).getByRole("checkbox", { name: "Refresh all tags" }),
    );
    await user.click(within(scan).getByRole("button", { name: "Scan" }));
    expect(backend.scanLibrary).toHaveBeenCalledWith(
      true,
      expect.any(Function),
    );

    progress({ phase: "processing", done: 50, total: 100 });
    const bar = await within(scan).findByRole("progressbar", {
      name: "Reading tags 50 of 100",
    });
    expect(bar).toHaveAttribute("aria-valuenow", "45");

    report({
      added: 3,
      updated: 1,
      unchanged: 96,
      missing: 0,
      deferred: 0,
      cancelled: false,
      failed: [],
      unavailable_roots: [],
      import: {
        checked: 0,
        with_findings: 0,
        with_problems: 0,
        failed: [],
        elapsed_ms: 0,
      },
      elapsed_ms: 1200,
    });
    expect(
      await within(scan).findByText(/3 added, 1 updated/),
    ).toBeInTheDocument();
    await waitFor(() => expect(backend.listTracks).toHaveBeenCalledTimes(2));
  });

  it("adds a library folder from the folder picker", async () => {
    backend.addRoot.mockResolvedValue({
      id: 1,
      path: "/Volumes/Music",
      added_at: 0,
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    backend.listRoots.mockResolvedValue([
      { id: 1, path: "/Volumes/Music", added_at: 0 },
    ]);
    await user.click(screen.getByRole("button", { name: "Add folder" }));
    await waitFor(() =>
      expect(backend.addRoot).toHaveBeenCalledWith("/Volumes/Music"),
    );
    expect(
      await screen.findByRole("button", { name: "Remove /Volumes/Music" }),
    ).toBeInTheDocument();
  });

  it("offers to scan only after adding a folder", async () => {
    backend.addRoot.mockResolvedValue({
      id: 1,
      path: "/Volumes/Music",
      added_at: 0,
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(screen.getByRole("button", { name: "Add folder" }));
    const dialog = await screen.findByRole("dialog", { name: "Folder added" });
    await user.click(
      within(dialog).getByRole("button", { name: "Scan folder only" }),
    );
    await waitFor(() => expect(backend.scanLibrary).toHaveBeenCalledTimes(1));
    expect(backend.auditTracks).not.toHaveBeenCalled();
    expect(backend.mapMusic).not.toHaveBeenCalled();
  });

  it("chains scan, audit and map after adding a folder", async () => {
    backend.scanLibrary.mockResolvedValue({
      added: 1,
      updated: 0,
      unchanged: 0,
      missing: 0,
      deferred: 0,
      cancelled: false,
      failed: [],
      unavailable_roots: [],
      elapsed_ms: 1,
    });
    backend.auditTracks.mockResolvedValue({
      analyzed: 1,
      skipped: 0,
      cancelled: false,
      verdicts: {
        pass: 1,
        warning: 0,
        suspect: 0,
        inconclusive: 0,
        unchecked: 0,
      },
      flagged: [],
      analyzer_version: 4,
      elapsed_ms: 1,
      decoded_with_ffmpeg: 0,
      ffmpeg_available: true,
    });
    backend.mapMusic.mockResolvedValue({
      analyzed: 0,
      mapped: 0,
      grids_checked: 0,
      grids_flagged: 0,
      failed: [],
      grid_failed: [],
      skipped: 0,
      stopped: false,
    });
    backend.addRoot.mockResolvedValue({
      id: 1,
      path: "/Volumes/Music",
      added_at: 0,
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(screen.getByRole("button", { name: "Add folder" }));
    await user.click(
      await screen.findByRole("button", { name: "Scan, audit & map" }),
    );
    await waitFor(() => expect(backend.mapMusic).toHaveBeenCalledTimes(1));
    const order = (m: { mock: { invocationCallOrder: number[] } }) =>
      m.mock.invocationCallOrder[0];
    expect(order(backend.scanLibrary)).toBeLessThan(order(backend.auditTracks));
    expect(order(backend.auditTracks)).toBeLessThan(order(backend.mapMusic));
  });

  it("does nothing more when the prompt is dismissed", async () => {
    backend.addRoot.mockResolvedValue({
      id: 1,
      path: "/Volumes/Music",
      added_at: 0,
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(screen.getByRole("button", { name: "Add folder" }));
    await user.click(await screen.findByRole("button", { name: "Not now" }));
    expect(screen.queryByRole("dialog", { name: "Folder added" })).toBeNull();
    expect(backend.scanLibrary).not.toHaveBeenCalled();
  });

  it("adds a library folder by path on Android", async () => {
    const ua = vi
      .spyOn(window.navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Linux; Android 15; Pixel 9)");
    try {
      backend.addRoot.mockResolvedValue({
        id: 2,
        path: "/storage/emulated/0/Music",
        added_at: 0,
      });
      const { user } = await renderApp();
      await user.click(screen.getByRole("button", { name: "Settings" }));
      const input = screen.getByRole("textbox", { name: "Music folder path" });
      expect(input).toHaveValue("/storage/emulated/0/Music");
      backend.listRoots.mockResolvedValue([
        { id: 2, path: "/storage/emulated/0/Music", added_at: 0 },
      ]);
      await user.click(screen.getByRole("button", { name: "Add folder" }));
      await waitFor(() =>
        expect(backend.addRoot).toHaveBeenCalledWith(
          "/storage/emulated/0/Music",
        ),
      );
      expect(
        await screen.findByRole("button", {
          name: "Remove /storage/emulated/0/Music",
        }),
      ).toBeInTheDocument();
    } finally {
      ua.mockRestore();
    }
  });

  it("adds a library folder from the Android interactive folder picker", async () => {
    const ua = vi
      .spyOn(window.navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Linux; Android 15; Pixel 9)");
    let picked: string | null = null;
    window.OvertoneAndroid = {
      pickFolder: () => {
        picked = JSON.stringify({ path: "/storage/emulated/0/Music/DnB" });
        window.__overtoneFolderPicked?.();
      },
      takePickedFolder: () => {
        const taken = picked;
        picked = null;
        return taken;
      },
    };
    try {
      backend.addRoot.mockResolvedValue({
        id: 3,
        path: "/storage/emulated/0/Music/DnB",
        added_at: 0,
      });
      const { user } = await renderApp();
      await user.click(screen.getByRole("button", { name: "Settings" }));
      backend.listRoots.mockResolvedValue([
        { id: 3, path: "/storage/emulated/0/Music/DnB", added_at: 0 },
      ]);
      await user.click(screen.getByRole("button", { name: "Choose folder" }));
      await waitFor(() =>
        expect(backend.addRoot).toHaveBeenCalledWith(
          "/storage/emulated/0/Music/DnB",
        ),
      );
      expect(
        await screen.findByRole("button", {
          name: "Remove /storage/emulated/0/Music/DnB",
        }),
      ).toBeInTheDocument();
    } finally {
      delete window.OvertoneAndroid;
      ua.mockRestore();
    }
  });

  it("explains when a picked Android folder has no path", async () => {
    const ua = vi
      .spyOn(window.navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Linux; Android 15; Pixel 9)");
    let picked: string | null = null;
    window.OvertoneAndroid = {
      pickFolder: () => {
        picked = JSON.stringify({ error: "unsupported" });
        window.__overtoneFolderPicked?.();
      },
      takePickedFolder: () => {
        const taken = picked;
        picked = null;
        return taken;
      },
    };
    try {
      const { user } = await renderApp();
      await user.click(screen.getByRole("button", { name: "Settings" }));
      await user.click(screen.getByRole("button", { name: "Choose folder" }));
      expect(
        await screen.findByText(/only use folders on this device/),
      ).toBeInTheDocument();
      expect(backend.addRoot).not.toHaveBeenCalled();
    } finally {
      delete window.OvertoneAndroid;
      ua.mockRestore();
    }
  });

  it("asks for Android storage access until it is granted", async () => {
    const ua = vi
      .spyOn(window.navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Linux; Android 15; Pixel 9)");
    let granted = false;
    const requestStorageAccess = vi.fn(() => {
      granted = true;
    });
    window.OvertoneAndroid = {
      hasStorageAccess: () => granted,
      requestStorageAccess,
    };
    try {
      const { user } = await renderApp();
      await user.click(screen.getByRole("button", { name: "Settings" }));
      await user.click(screen.getByRole("button", { name: "Allow access" }));
      expect(requestStorageAccess).toHaveBeenCalledOnce();
      act(() => {
        document.dispatchEvent(new Event("visibilitychange"));
      });
      expect(
        screen.queryByRole("button", { name: "Allow access" }),
      ).not.toBeInTheDocument();
    } finally {
      delete window.OvertoneAndroid;
      ua.mockRestore();
    }
  });
});

describe("Metadata lookup settings", () => {
  it("saves credentials without showing them back", async () => {
    backend.setLookupSettings.mockResolvedValue({
      acoustid_key_set: true,
      discogs_token_set: false,
      contact: null,
      providers: ["acoustid", "musicbrainz"],
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const card = screen.getByRole("region", { name: "Metadata lookup" });
    await user.type(within(card).getByLabelText(/AcoustID key/), "secret");
    await user.click(within(card).getByRole("button", { name: "Save" }));
    expect(backend.setLookupSettings).toHaveBeenCalledWith("secret", null, "");
    await waitFor(() =>
      expect(
        within(card).getByText("Searches AcoustID, MusicBrainz"),
      ).toBeInTheDocument(),
    );
    expect(within(card).getByLabelText(/AcoustID key/)).toHaveValue("");
  });
});

describe("Import check settings", () => {
  it("keeps the Info-frame caution off until turned on", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const card = screen.getByRole("region", { name: "Import check" });
    const toggle = within(card).getByRole("checkbox", {
      name: /Info frame may shift cues/,
    });
    await waitFor(() => expect(toggle).toBeEnabled());
    expect(toggle).not.toBeChecked();
    await user.click(toggle);
    expect(backend.setShowInfoFrameCaution).toHaveBeenCalledWith(true);
    await waitFor(() => expect(toggle).toBeChecked());
  });
});

describe("Playback settings", () => {
  it("chooses an output device and marks a disconnected one", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const card = screen.getByRole("region", { name: "Playback" });
    const select = within(card).getByRole("combobox", {
      name: "Output device",
    });
    await waitFor(() => expect(select).toBeEnabled());
    expect(
      within(select).getByRole("option", {
        name: "System default (MacBook Pro Speakers)",
      }),
    ).toBeInTheDocument();

    await user.selectOptions(select, "DDJ-FLX4");
    expect(backend.setAudioOutputDevice).toHaveBeenCalledWith({
      id: "coreaudio:ddj",
      name: "DDJ-FLX4",
    });
    await waitFor(() => expect(select).toHaveValue("coreaudio:ddj"));

    await user.selectOptions(select, "System default (MacBook Pro Speakers)");
    expect(backend.setAudioOutputDevice).toHaveBeenLastCalledWith(null);
  });

  it("keeps a chosen device that isn't connected", async () => {
    backend.audioOutputDevices.mockResolvedValue({
      devices: [{ id: "coreaudio:speakers", name: "MacBook Pro Speakers" }],
      default_id: "coreaudio:speakers",
      selected: { id: "coreaudio:ddj", name: "DDJ-FLX4" },
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const card = screen.getByRole("region", { name: "Playback" });
    const select = within(card).getByRole("combobox", {
      name: "Output device",
    });
    await waitFor(() => expect(select).toHaveValue("coreaudio:ddj"));
    expect(
      within(select).getByRole("option", { name: "DDJ-FLX4 (disconnected)" }),
    ).toBeInTheDocument();
    expect(within(card).getByText(/isn't connected/)).toBeInTheDocument();
  });
});

describe("Apple on-device features", () => {
  const unsupported = { state: "unsupported" as const, message: null };

  it("says nothing on a Mac without them", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.queryByRole("region", { name: "Apple on-device features" }),
    ).toBeNull();
  });

  it("says nothing when everything works", async () => {
    backend.appleFeatures.mockResolvedValue({
      music_understanding: { state: "ready", message: null },
      foundation_models: { state: "ready", message: null },
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.queryByRole("region", { name: "Apple on-device features" }),
    ).toBeNull();
  });

  it("explains a supported feature that isn't working, and checks again", async () => {
    backend.appleFeatures.mockResolvedValue({
      music_understanding: unsupported,
      foundation_models: {
        state: "setup",
        message: "macOS is still downloading the model.",
      },
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const card = await screen.findByRole("region", {
      name: "Apple on-device features",
    });
    expect(within(card).getByText("Apple Intelligence")).toBeTruthy();
    expect(
      within(card).getByText("macOS is still downloading the model."),
    ).toBeTruthy();
    expect(within(card).queryByText("Music Understanding")).toBeNull();

    backend.appleFeatures.mockResolvedValue({
      music_understanding: unsupported,
      foundation_models: { state: "ready", message: null },
    });
    await user.click(within(card).getByRole("button", { name: "Check again" }));
    expect(backend.appleFeatures).toHaveBeenLastCalledWith(true);
    await waitFor(() =>
      expect(
        screen.queryByRole("region", { name: "Apple on-device features" }),
      ).toBeNull(),
    );
  });
});

describe("Quality audit", () => {
  const report = (cancelled: boolean): AuditReport => ({
    analyzed: cancelled ? 3 : 10,
    skipped: cancelled ? 7 : 0,
    cancelled,
    verdicts: {
      pass: 3,
      warning: 0,
      suspect: 0,
      inconclusive: 0,
      unchecked: 0,
    },
    flagged: [],
    analyzer_version: 4,
    elapsed_ms: 10,
    decoded_with_ffmpeg: 0,
    ffmpeg_available: true,
  });

  beforeEach(() => {
    backend.appleFeatures.mockResolvedValue({
      music_understanding: { state: "ready", message: null },
      foundation_models: { state: "ready", message: null },
    });
    backend.mapMusic.mockResolvedValue({
      analyzed: 0,
      mapped: 0,
      failed: [],
      skipped: 0,
      cancelled: false,
      stopped: null,
      elapsed_ms: 0,
    });
  });

  async function auditPending() {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const audit = screen.getByRole("region", { name: "Quality audit" });
    await user.click(
      within(audit).getByRole("button", { name: "Audit pending tracks" }),
    );
    await waitFor(() => expect(backend.auditTracks).toHaveBeenCalled());
  }

  it("maps new tracks after a finished audit", async () => {
    backend.auditTracks.mockResolvedValue(report(false));
    await auditPending();
    await waitFor(() => expect(backend.mapMusic).toHaveBeenCalled());
  });

  it("stops after a cancelled audit instead of mapping tracks", async () => {
    backend.auditTracks.mockResolvedValue(report(true));
    await auditPending();
    await screen.findAllByText(/3 analyzed/);
    expect(backend.mapMusic).not.toHaveBeenCalled();
  });

  it("can't start while another job holds the slot", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    useJobs.setState({
      background: {
        kind: "music",
        running: true,
        done: 1,
        total: 10,
        cancelling: false,
      },
    });
    const audit = screen.getByRole("region", { name: "Quality audit" });
    expect(
      await within(audit).findByRole("button", {
        name: "Audit pending tracks",
      }),
    ).toBeDisabled();
    expect(
      within(audit).getByRole("button", { name: "Re-audit all" }),
    ).toBeDisabled();
  });
});
