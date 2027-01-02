import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { handleAndroidBack } from "../lib/androidBack";
import { backend } from "../lib/backend";
import * as platform from "../lib/platform";
import { useLibrary } from "../store/library";
import { useConfirm } from "../store/confirm";
import { useToasts } from "../store/toasts";
import { useUi } from "../store/ui";
import { CompanionCard } from "./CompanionSettings";

// Stands in for the camera: a test calls `scan` with a code's text.
let scan: (text: string) => string | null = () => null;
vi.mock("./QrScanner", () => ({
  QrScanner: ({ onScan }: { onScan: typeof scan }) => {
    scan = onScan;
    return <p>Camera</p>;
  },
}));

const SYNCED = {
  host_id: "mac-1",
  ops_pushed: 0,
  ops_skipped: 0,
  set_sheets_error: null,
  import: {
    server_rev: 3,
    unchanged: false,
    tracks_imported: 12,
    tracks_removed: 0,
    vibes_synced: 2,
  },
};

describe("CompanionCard", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    useUi.setState({ view: "settings", modal: null });
    useLibrary.setState({ vibes: [] });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("turns off hosting for phones while this Mac mirrors a home server", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(false);
    vi.spyOn(backend, "companionServerStatus").mockResolvedValue({
      running: false,
      port: null,
      host_id: "mac-1",
      host_name: "Mac",
      urls: [],
      devices: [],
      transcode_available: true,
    });
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([
      {
        host: {
          host_id: "pi-1",
          name: "Home server",
          base_url: "https://pi.example.ts.net",
          last_rev: 1,
          last_synced_at: null,
          audio_quality: "original",
          cache_limit_mb: 4096,
          created_at: 1,
        },
        config: {
          host_id: "pi-1",
          root: "/m",
          all_tracks: false,
          vibe_slugs: [],
          vibe_ids: {},
        },
        linked: 0,
        superseded: [],
        gone: [],
        pending_ops: 0,
        rejected_ops: [],
      },
    ]);
    render(<CompanionCard />);
    const start = await screen.findByRole("button", { name: /Start host/i });
    await waitFor(() => expect(start).toBeDisabled());
    // Making a pairing code starts the host too.
    expect(screen.getByRole("button", { name: /Pair a phone/ })).toBeDisabled();
    expect(
      screen.getByText(/Pair your phone with the home server/),
    ).toBeInTheDocument();
  });

  it("starts the desktop host and creates a pairing code", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(false);
    vi.spyOn(backend, "companionServerStatus").mockResolvedValue({
      running: false,
      port: null,
      host_id: "mac-1",
      host_name: "Jackson's MacBook Air",
      urls: [],
      devices: [],
      transcode_available: true,
    });
    vi.spyOn(backend, "companionStartServer").mockResolvedValue({
      running: true,
      port: 4242,
      host_id: "mac-1",
      host_name: "Jackson's MacBook Air",
      urls: ["http://192.168.1.42:4242"],
      devices: [],
      transcode_available: true,
    });
    vi.spyOn(backend, "companionCreatePairing").mockResolvedValue({
      protocol_version: 1,
      host_id: "mac-1",
      host_name: "Jackson's MacBook Air",
      urls: ["http://192.168.1.42:4242"],
      code: "654321",
      expires_at: Date.now() + 300_000,
    });

    const user = userEvent.setup();
    render(<CompanionCard />);

    await waitFor(() =>
      expect(screen.getByText("Stopped")).toBeInTheDocument(),
    );

    await user.click(screen.getByRole("button", { name: /Start host/i }));
    await waitFor(() =>
      expect(screen.getByText("Listening")).toBeInTheDocument(),
    );

    await user.click(screen.getByRole("button", { name: /Pair a phone/i }));
    await waitFor(() => expect(screen.getByText("654321")).toBeInTheDocument());
  });

  it("ends the pairing on screen once a phone has used the code", async () => {
    vi.useFakeTimers();
    vi.spyOn(platform, "isAndroid").mockReturnValue(false);
    useToasts.setState({ toasts: [] });
    const server = {
      running: true,
      port: 4242,
      host_id: "mac-1",
      host_name: "Studio Mac",
      urls: ["http://192.168.1.42:4242"],
      devices: [],
      transcode_available: true,
    };
    const status = vi
      .spyOn(backend, "companionServerStatus")
      .mockResolvedValue(server);
    vi.spyOn(backend, "companionCreatePairing").mockResolvedValue({
      protocol_version: 1,
      host_id: "mac-1",
      host_name: "Studio Mac",
      urls: server.urls,
      code: "654321",
      expires_at: Date.now() + 300_000,
    });
    render(<CompanionCard />);
    await act(() => vi.advanceTimersByTimeAsync(0));
    fireEvent.click(screen.getByRole("button", { name: /Pair a phone/i }));
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(
      screen.getByRole("img", { name: "Pairing QR code" }),
    ).toBeInTheDocument();

    status.mockResolvedValue({
      ...server,
      devices: [
        {
          device_id: "phone-1",
          name: "Pixel",
          created_at: 1,
          last_seen_at: null,
          revoked_at: null,
        },
      ],
    });
    await act(() => vi.advanceTimersByTimeAsync(2000));
    expect(screen.queryByText("654321")).toBeNull();
    expect(screen.getByText("Pixel")).toBeInTheDocument();
    expect(useToasts.getState().toasts.map((t) => t.message)).toContain(
      "Paired with Pixel.",
    );
  });

  it("prefills an editable Android device name", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    vi.spyOn(backend, "companionStatus").mockResolvedValue({ hosts: [] });
    vi.stubGlobal("OvertoneAndroid", { deviceName: () => " Jackson's S25 " });
    try {
      render(<CompanionCard />);
      const input = await screen.findByLabelText("Phone name");
      expect(input).toHaveValue("Jackson's S25");
      fireEvent.change(input, { target: { value: "DJ phone" } });
      expect(input).toHaveValue("DJ phone");
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("pairs by scanning the Mac's QR code", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    vi.spyOn(backend, "companionStatus").mockResolvedValue({ hosts: [] });
    const pair = vi.spyOn(backend, "companionPair").mockResolvedValue(SYNCED);
    const user = userEvent.setup();
    render(<CompanionCard />);

    await user.click(
      await screen.findByRole("button", { name: "Scan QR code" }),
    );
    act(() => {
      expect(scan("https://example.com")).toMatch(/isn't an Overtone/);
    });
    act(() => {
      scan(
        "overtone://pair?host=mac-1&code=654321&url=10.0.0.5:4242&url=100.64.0.9:4242",
      );
    });

    await waitFor(() =>
      expect(pair).toHaveBeenCalledWith(
        ["10.0.0.5:4242", "100.64.0.9:4242"],
        "654321",
        "Android Phone",
        "mac-1",
      ),
    );
    expect(screen.queryByText("Camera")).toBeNull();
  });

  it("closes the scanner with Android's back gesture", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    vi.spyOn(backend, "companionStatus").mockResolvedValue({ hosts: [] });
    const user = userEvent.setup();
    render(<CompanionCard />);
    await user.click(
      await screen.findByRole("button", { name: "Scan QR code" }),
    );
    expect(screen.getByText("Camera")).toBeInTheDocument();
    act(() => {
      expect(handleAndroidBack()).toBe(true);
    });
    expect(screen.queryByText("Camera")).toBeNull();
    expect(useUi.getState().view).toBe("settings");
  });

  it("pairs an Android phone with a desktop host", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    const statusSpy = vi
      .spyOn(backend, "companionStatus")
      .mockResolvedValueOnce({ hosts: [] })
      .mockResolvedValue({
        hosts: [
          {
            host: {
              host_id: "mac-1",
              name: "Jackson's MacBook Air",
              base_url: "http://192.168.1.42:4242",
              last_rev: 3,
              last_synced_at: Date.now(),
              audio_quality: "original",
              cache_limit_mb: 4096,
              created_at: Date.now(),
            },
            pending_ops: 0,
            cache_bytes: 0,
            pinned_vibes: [],
            rejected_ops: [],
          },
        ],
      });
    const pairSpy = vi.spyOn(backend, "companionPair").mockResolvedValue({
      host_id: "mac-1",
      ops_pushed: 0,
      ops_skipped: 0,
      set_sheets_error: null,
      import: {
        server_rev: 3,
        unchanged: false,
        tracks_imported: 12,
        tracks_removed: 0,
        vibes_synced: 2,
      },
    });
    vi.spyOn(backend, "appStatus").mockResolvedValue({
      version: "0.1.0",
      library_path: "/data/library.sqlite",
      library: {
        schema_version: 17,
        track_count: 12,
        missing_count: 0,
        vibe_count: 2,
        needs_review_count: 0,
      },
    });
    vi.spyOn(backend, "listTracks").mockResolvedValue([]);
    vi.spyOn(backend, "listVibes").mockResolvedValue([]);

    const user = userEvent.setup();
    render(<CompanionCard />);

    await waitFor(() =>
      expect(screen.getByLabelText("Mac's address")).toBeInTheDocument(),
    );

    await user.type(
      screen.getByLabelText("Mac's address"),
      "http://192.168.1.42:4242",
    );
    await user.type(screen.getByLabelText("6-digit pairing code"), "654321");
    await user.click(screen.getByRole("button", { name: /Pair and sync/i }));

    await waitFor(() =>
      expect(pairSpy).toHaveBeenCalledWith(
        ["http://192.168.1.42:4242"],
        "654321",
        "Android Phone",
        null,
      ),
    );
    await waitFor(() =>
      expect(screen.getByText("Jackson's MacBook Air")).toBeInTheDocument(),
    );
    // On opening, after pairing, and with the planned sets the sync brought.
    expect(statusSpy).toHaveBeenCalledTimes(3);
  });

  describe("with a paired Mac", () => {
    const host = {
      host_id: "mac-1",
      name: "Studio Mac",
      base_url: "http://192.168.1.42:4242",
      last_rev: 3,
      last_synced_at: null,
      audio_quality: "original" as const,
      cache_limit_mb: 4096,
      created_at: 1,
    };
    const toasts = () => useToasts.getState().toasts.map((t) => t.message);

    beforeEach(() => {
      vi.spyOn(platform, "isAndroid").mockReturnValue(true);
      useToasts.setState({ toasts: [] });
      vi.spyOn(backend, "companionStatus").mockResolvedValue({
        hosts: [
          {
            host,
            pending_ops: 2,
            cache_bytes: 0,
            pinned_vibes: ["peak"],
            rejected_ops: [],
          },
        ],
      });
    });

    it("lists the edits the Mac didn't take, and dismisses one", async () => {
      const rejected = {
        id: 5,
        host_id: "mac-1",
        kind: "vibe_assign",
        payload: JSON.stringify({ kind: "vibe_assign", vibe_slug: "dubs" }),
        reason: "a newer edit to this was already applied",
        created_at: 1_700_000_000_000,
        rejected_at: 1_700_000_100_000,
      };
      vi.spyOn(backend, "companionStatus").mockResolvedValue({
        hosts: [
          {
            host,
            pending_ops: 0,
            cache_bytes: 0,
            pinned_vibes: [],
            rejected_ops: [rejected],
          },
        ],
      });
      const dismiss = vi
        .spyOn(backend, "companionDismissRejectedOp")
        .mockResolvedValue(true);
      const user = userEvent.setup();
      render(<CompanionCard />);

      const list = await screen.findByRole("region", {
        name: "Edits your Mac didn't take",
      });
      expect(list).toHaveTextContent("Add a track to dubs");
      await user.click(screen.getByRole("button", { name: "Dismiss" }));
      expect(dismiss).toHaveBeenCalledWith(5);
    });

    it("changes the address without unpairing", async () => {
      const setAddress = vi
        .spyOn(backend, "companionSetAddress")
        .mockResolvedValue(host);
      const unpair = vi.spyOn(backend, "companionUnpair");
      const user = userEvent.setup();
      render(<CompanionCard />);

      await user.click(
        await screen.findByRole("button", { name: "Reconnect" }),
      );
      const field = screen.getByLabelText("Mac's address");
      expect(field).toHaveValue(host.base_url);
      await user.clear(field);
      await user.type(field, "10.0.0.7");
      await user.click(screen.getByRole("button", { name: "Save address" }));

      expect(setAddress).toHaveBeenCalledWith("mac-1", "10.0.0.7");
      expect(unpair).not.toHaveBeenCalled();
      await waitFor(() =>
        expect(screen.queryByLabelText("Mac's address")).toBeNull(),
      );
    });

    it("reconnects only with the same Mac's QR code", async () => {
      const pair = vi.spyOn(backend, "companionPair").mockResolvedValue(SYNCED);
      const user = userEvent.setup();
      render(<CompanionCard />);

      await user.click(
        await screen.findByRole("button", { name: "Reconnect" }),
      );
      await user.click(screen.getByRole("button", { name: "Scan QR code" }));
      act(() => {
        expect(
          scan("overtone://pair?host=mac-2&code=111111&url=10.0.0.6:4242"),
        ).toBe("That code is from another Mac, not Studio Mac.");
      });
      expect(pair).not.toHaveBeenCalled();
      act(() => {
        scan("overtone://pair?host=mac-1&code=222222&url=10.0.0.7:4242");
      });
      await waitFor(() =>
        expect(pair).toHaveBeenCalledWith(
          ["10.0.0.7:4242"],
          "222222",
          "Android Phone",
          "mac-1",
        ),
      );
    });

    it("shows what a sync brought in without a restart", async () => {
      useLibrary.setState({ load: "ready", vibes: [] });
      vi.spyOn(backend, "companionSync").mockResolvedValue({
        host_id: "mac-1",
        ops_pushed: 0,
        ops_skipped: 0,
        set_sheets_error: null,
        import: {
          server_rev: 4,
          unchanged: false,
          tracks_imported: 1,
          tracks_removed: 0,
          vibes_synced: 1,
        },
      });
      vi.spyOn(backend, "appStatus").mockResolvedValue({
        version: "0.1.0",
        library_path: "/data/library.sqlite",
        library: {
          schema_version: 18,
          track_count: 0,
          missing_count: 0,
          vibe_count: 1,
          needs_review_count: 0,
        },
      });
      vi.spyOn(backend, "listTracks").mockResolvedValue([]);
      vi.spyOn(backend, "damagedTracks").mockResolvedValue([]);
      vi.spyOn(backend, "importProblemTracks").mockResolvedValue([]);
      vi.spyOn(backend, "musicSummaries").mockResolvedValue([]);
      vi.spyOn(backend, "listVibes").mockResolvedValue([
        { id: 1, path: "Peak", created_at: 1, track_count: 1 },
      ]);
      const user = userEvent.setup();
      render(<CompanionCard />);

      await user.click(await screen.findByRole("button", { name: "Sync now" }));
      expect(
        await screen.findByRole("button", { name: "Peak" }),
      ).toBeInTheDocument();
    });

    it("warns about unsynced edits before unpairing", async () => {
      const unpair = vi.spyOn(backend, "companionUnpair");
      const user = userEvent.setup();
      render(<CompanionCard />);

      await user.click(await screen.findByRole("button", { name: "Unpair" }));
      const { request, resolve } = useConfirm.getState();
      expect(request?.body).toContain("2 edits you haven't synced");
      resolve?.(false);
      await waitFor(() =>
        expect(screen.getByRole("button", { name: "Unpair" })).toBeEnabled(),
      );
      expect(unpair).not.toHaveBeenCalled();
    });

    it("says when pinned downloads failed and why", async () => {
      vi.spyOn(backend, "companionDownloadPinned").mockResolvedValue({
        downloaded: 0,
        failed: 4,
        cache_bytes: 0,
        error: "connection refused",
        maps_fetched: 0,
      });
      const user = userEvent.setup();
      render(<CompanionCard />);
      await user.click(
        await screen.findByRole("button", { name: "Download pinned" }),
      );
      await waitFor(() =>
        expect(toasts().join()).toMatch(/4 failed: connection refused/),
      );
    });

    it("says how many track maps came with pinned downloads", async () => {
      vi.spyOn(backend, "companionDownloadPinned").mockResolvedValue({
        downloaded: 0,
        failed: 0,
        cache_bytes: 0,
        error: null,
        maps_fetched: 3,
      });
      const user = userEvent.setup();
      render(<CompanionCard />);
      await user.click(
        await screen.findByRole("button", { name: "Download pinned" }),
      );
      await waitFor(() => expect(toasts().join()).toMatch(/3 track maps/));
    });
  });
});
