import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { backend } from "../lib/backend";
import * as platform from "../lib/platform";
import type {
  MirrorPreview,
  MirrorProgress,
  MirrorStatus,
  ServerMirrorReport,
} from "../lib/types";
import { useConfirm } from "../store/confirm";
import { useLibrary } from "../store/library";
import { useToasts } from "../store/toasts";
import { useUi } from "../store/ui";
import { MirrorCard } from "./MirrorSettings";

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(async () => "/Volumes/DJ/Mirror"),
}));

const HOST = {
  host_id: "pi-1",
  name: "Home server",
  base_url: "https://pi.example.ts.net",
  last_rev: 1,
  last_synced_at: null,
  audio_quality: "original" as const,
  cache_limit_mb: 4096,
  created_at: 1,
};

const STATUS: MirrorStatus = {
  host: HOST,
  config: {
    host_id: "pi-1",
    root: "/Volumes/DJ/Mirror",
    all_tracks: false,
    vibe_slugs: ["dubs"],
    vibe_ids: { dubs: 1 },
  },
  linked: 18,
  superseded: [],
  gone: [],
  pending_ops: 0,
  rejected_ops: [],
};

const PREVIEW: MirrorPreview = {
  plan: {
    link: [],
    moved: [],
    download: [
      {
        remote_track_id: 1,
        file_name: "New.flac",
        file_size: 50 * 1024 * 1024,
        audio_hash: "h",
      },
    ],
    superseded: [],
    replaced: [],
    gone: [],
    back: [],
    unmatched: [],
    already: 18,
    missing_vibes: [],
  },
  download_bytes: 50 * 1024 * 1024,
  free_bytes: 10 * 1024 * 1024 * 1024,
  fits: true,
  server_vibes: [
    { slug: "dubs", path: "Dubs" },
    { slug: "rollers", path: "Rollers" },
  ],
};

const REPORT: ServerMirrorReport = {
  linked: 0,
  moved: 0,
  downloaded: 1,
  superseded: 0,
  gone: 0,
  failed: [],
  out_of_space: false,
  cancelled: false,
  stopped: null,
  missing_vibes: [],
  bytes_downloaded: 50 * 1024 * 1024,
  edits_sent: 0,
  edits_rejected: 0,
};

describe("MirrorCard", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.spyOn(platform, "isAndroid").mockReturnValue(false);
    useToasts.setState({ toasts: [] });
    useUi.setState({ view: "settings" });
  });

  it("pairs with a server using a pasted pairing link", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([]);
    const pair = vi.spyOn(backend, "mirrorPair").mockResolvedValue(STATUS);
    const user = userEvent.setup();
    render(<MirrorCard />);

    const address = await screen.findByLabelText("Server address");
    await user.click(address);
    await user.paste(
      "overtone://pair?host=pi-1&code=123456&url=https://pi.example.ts.net",
    );
    expect(address).toHaveValue("https://pi.example.ts.net");
    expect(screen.getByLabelText("Server pairing code")).toHaveValue("123456");
    await user.click(
      screen.getByRole("button", { name: /Choose mirror folder/ }),
    );
    await user.click(
      await screen.findByRole("button", { name: "Pair with the server" }),
    );
    expect(pair).toHaveBeenCalledWith(
      ["https://pi.example.ts.net"],
      "123456",
      "Mac mirror",
      "/Volumes/DJ/Mirror",
    );
  });

  it("checks the size, then mirrors, and the library shows the new tracks", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
    vi.spyOn(backend, "mirrorPreview").mockResolvedValue(PREVIEW);
    const run = vi
      .spyOn(backend, "mirrorRun")
      .mockImplementation(async (_, onProgress) => {
        onProgress?.({ done: 0, total: 1, file_name: "New.flac" });
        return REPORT;
      });
    // The real store reloads from these after the run.
    const listTracks = vi.spyOn(backend, "listTracks").mockResolvedValue([]);
    vi.spyOn(backend, "listVibes").mockResolvedValue([]);
    vi.spyOn(backend, "damagedTracks").mockResolvedValue([]);
    vi.spyOn(backend, "importProblemTracks").mockResolvedValue([]);
    vi.spyOn(backend, "appStatus").mockResolvedValue({
      version: "x",
      library_path: "/l",
      library: {
        schema_version: 21,
        track_count: 19,
        missing_count: 0,
        vibe_count: 0,
        needs_review_count: 0,
      },
    });
    const user = userEvent.setup();
    render(<MirrorCard />);

    await user.click(
      await screen.findByRole("button", { name: /Check the server/ }),
    );
    expect(await screen.findByRole("status")).toHaveTextContent(
      "1 track to download (50.0 MB)",
    );
    expect(screen.getByRole("status")).toHaveTextContent("18 already mirrored");

    await user.click(screen.getByRole("button", { name: /Mirror now/ }));
    await waitFor(() =>
      expect(run).toHaveBeenCalledWith("pi-1", expect.any(Function)),
    );
    await waitFor(() => expect(listTracks).toHaveBeenCalled());
    await waitFor(() =>
      expect(useLibrary.getState().status?.library.track_count).toBe(19),
    );
    expect(
      useToasts
        .getState()
        .toasts.map((t) => t.message)
        .join(" "),
    ).toContain("Downloaded 1 track");
  });

  it("will not start when the files do not fit on the disk", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
    vi.spyOn(backend, "mirrorPreview").mockResolvedValue({
      ...PREVIEW,
      // More than the download, but not with the space a pass leaves free.
      free_bytes: 60 * 1024 * 1024,
      fits: false,
    });
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(
      await screen.findByRole("button", { name: /Check the server/ }),
    );
    expect(await screen.findByRole("status")).toHaveTextContent("does not fit");
    expect(screen.getByRole("button", { name: /Mirror now/ })).toBeDisabled();
  });

  it("never counts past the last file", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
    let finish: (report: ServerMirrorReport) => void = () => {};
    let report: ((progress: MirrorProgress) => void) | undefined;
    vi.spyOn(backend, "mirrorRun").mockImplementation((_, onProgress) => {
      report = onProgress;
      return new Promise((resolve) => {
        finish = resolve;
      });
    });
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(await screen.findByRole("button", { name: /Mirror now/ }));
    act(() => report?.({ done: 1, total: 2, file_name: "B.flac" }));
    expect(screen.getByRole("status")).toHaveTextContent(
      "Downloading 2 of 2: B.flac",
    );
    act(() => report?.({ done: 2, total: 2, file_name: "" }));
    expect(screen.getByRole("status")).toHaveTextContent("Finishing");
    vi.spyOn(backend, "mirrorCancel").mockRejectedValue(new Error("no reply"));
    await user.click(screen.getByRole("button", { name: "Stop" }));
    expect(useToasts.getState().toasts.at(-1)?.message).toBe(
      "Couldn't stop the mirror: no reply",
    );
    await act(async () => finish(REPORT));
  });

  it("asks before mirroring everything, and chooses Vibes without asking", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
    vi.spyOn(backend, "mirrorPreview").mockResolvedValue(PREVIEW);
    const scope = vi.spyOn(backend, "mirrorSetScope").mockResolvedValue(STATUS);
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(
      await screen.findByRole("button", { name: /Check the server/ }),
    );
    await user.click(await screen.findByLabelText("Rollers"));
    expect(scope).toHaveBeenLastCalledWith(
      "pi-1",
      "/Volumes/DJ/Mirror",
      false,
      ["dubs", "rollers"],
    );

    await user.click(screen.getByLabelText("Everything on the server"));
    expect(useConfirm.getState().request).not.toBeNull();
    expect(scope).toHaveBeenCalledTimes(1);
  });

  it("lists what the server dropped or replaced, and says files stay", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([
      {
        ...STATUS,
        gone: [{ track_id: 9, path: "/Volumes/DJ/Mirror/Gone.flac" }],
        superseded: [{ track_id: 4, path: "/Volumes/DJ/Mirror/Old.flac" }],
      },
    ]);
    render(<MirrorCard />);
    const gone = await screen.findByRole("region", {
      name: "Removed from the server",
    });
    expect(gone).toHaveTextContent("/Volumes/DJ/Mirror/Gone.flac");
    expect(gone).toHaveTextContent("never deletes your files");
    expect(
      screen.getByRole("region", { name: "Replaced on the server" }),
    ).toHaveTextContent("Old.flac");
  });

  it("asks a phone's backend nothing, because it has no mirror command", () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    const status = vi.spyOn(backend, "mirrorStatus").mockResolvedValue([]);
    const { container } = render(<MirrorCard />);
    expect(container).toBeEmptyDOMElement();
    expect(status).not.toHaveBeenCalled();
  });

  it("shows its heading before the mirror has loaded", () => {
    vi.spyOn(backend, "mirrorStatus").mockReturnValue(new Promise(() => {}));
    render(<MirrorCard />);
    expect(
      screen.getByRole("region", { name: "Home server mirror" }),
    ).toBeInTheDocument();
  });

  it("lists edits the server turned down, and lets you dismiss them", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([
      {
        ...STATUS,
        pending_ops: 2,
        rejected_ops: [
          {
            id: 5,
            host_id: "pi-1",
            kind: "vibe_assign",
            payload: JSON.stringify({ vibe_slug: "dubs" }),
            reason: "a newer edit to this was already applied",
            created_at: 1,
            rejected_at: 2,
          },
        ],
      },
    ]);
    const dismiss = vi
      .spyOn(backend, "companionDismissRejectedOp")
      .mockResolvedValue(true);
    const user = userEvent.setup();
    render(<MirrorCard />);
    const list = await screen.findByRole("region", {
      name: "Edits the server didn't take",
    });
    expect(list).toHaveTextContent("Add a track to dubs");
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(dismiss).toHaveBeenCalledWith(5);

    // Ending the mirror says that unsent edits go with it.
    await user.click(screen.getByRole("button", { name: /Stop mirroring/ }));
    expect(useConfirm.getState().request?.body).toContain("2 edits");
  });

  it("tells the rest of Settings when the mirror changes", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
    vi.spyOn(backend, "mirrorPreview").mockResolvedValue(PREVIEW);
    vi.spyOn(backend, "mirrorSetScope").mockResolvedValue(STATUS);
    const changed = vi.fn();
    const user = userEvent.setup();
    render(<MirrorCard onChanged={changed} />);
    await user.click(await screen.findByLabelText("dubs"));
    await waitFor(() => expect(changed).toHaveBeenCalled());
  });

  /** A backend that keeps what is saved, as the real one does. */
  function keepingScope(initial: MirrorStatus = STATUS) {
    let stored = initial;
    vi.spyOn(backend, "mirrorStatus").mockImplementation(async () => [stored]);
    return vi
      .spyOn(backend, "mirrorSetScope")
      .mockImplementation(async (_host, _root, all, slugs) => {
        stored = {
          ...stored,
          config: { ...stored.config, all_tracks: all, vibe_slugs: slugs },
        };
        return stored;
      });
  }

  const THREE: MirrorPreview = {
    ...PREVIEW,
    server_vibes: [
      { slug: "dubs", path: "Dubs" },
      { slug: "rollers", path: "Rollers" },
      { slug: "deep", path: "Deep" },
    ],
  };

  it("keeps all the server's Vibes in the list after one is ticked", async () => {
    keepingScope();
    vi.spyOn(backend, "mirrorPreview").mockResolvedValue(THREE);
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(
      await screen.findByRole("button", { name: /Check the server/ }),
    );
    expect(await screen.findAllByRole("checkbox")).toHaveLength(3);

    await user.click(screen.getByLabelText("Rollers"));
    expect(screen.getAllByRole("checkbox")).toHaveLength(3);
    expect(screen.getByLabelText("Rollers")).toBeChecked();
    expect(screen.getByLabelText("Dubs")).toBeChecked();
    expect(screen.getByLabelText("Deep")).not.toBeChecked();
    // The plan is out of date after a change, so it goes.
    expect(screen.queryByText(/to download/)).not.toBeInTheDocument();
  });

  /** A save that finishes when the test says so. */
  function slowSaves() {
    const finish: Array<() => void> = [];
    const saves: string[][] = [];
    let stored = STATUS;
    vi.spyOn(backend, "mirrorStatus").mockImplementation(async () => [stored]);
    const spy = vi.spyOn(backend, "mirrorSetScope").mockImplementation(
      (_host, _root, all, slugs) =>
        new Promise<MirrorStatus>((resolve) => {
          saves.push(slugs);
          finish.push(() => {
            stored = {
              ...stored,
              config: { ...stored.config, all_tracks: all, vibe_slugs: slugs },
            };
            resolve(stored);
          });
        }),
    );
    return { spy, saves, finish };
  }

  it("saves two quick ticks in order, each on top of the last", async () => {
    const { saves, finish } = slowSaves();
    vi.spyOn(backend, "mirrorPreview").mockResolvedValue(THREE);
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(
      await screen.findByRole("button", { name: /Check the server/ }),
    );
    await user.click(await screen.findByLabelText("Rollers"));
    await user.click(screen.getByLabelText("Deep"));
    // Both show at once, before anything is saved.
    expect(screen.getByLabelText("Rollers")).toBeChecked();
    expect(screen.getByLabelText("Deep")).toBeChecked();
    expect(saves).toEqual([["dubs", "rollers"]]);

    finish[0]();
    await waitFor(() => expect(saves).toHaveLength(2));
    expect(saves[1]).toEqual(["dubs", "rollers", "deep"]);
    finish[1]();
    await waitFor(() =>
      expect(screen.getByRole("button", { name: /Mirror now/ })).toBeEnabled(),
    );
    expect(screen.getByLabelText("Rollers")).toBeChecked();
    expect(screen.getByLabelText("Deep")).toBeChecked();
  });

  it("does not check or mirror until the choice is saved", async () => {
    const { finish } = slowSaves();
    vi.spyOn(backend, "mirrorPreview").mockResolvedValue(THREE);
    const run = vi.spyOn(backend, "mirrorRun").mockResolvedValue(REPORT);
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(
      await screen.findByRole("button", { name: /Check the server/ }),
    );
    await user.click(await screen.findByLabelText("Rollers"));

    expect(screen.getByRole("button", { name: /Mirror now/ })).toBeDisabled();
    expect(
      screen.getByRole("button", { name: /Check the server/ }),
    ).toBeDisabled();
    await user.click(screen.getByRole("button", { name: /Mirror now/ }));
    expect(run).not.toHaveBeenCalled();

    finish[0]();
    await waitFor(() =>
      expect(screen.getByRole("button", { name: /Mirror now/ })).toBeEnabled(),
    );
  });

  it("shows why a choice was not saved and goes back to what is stored", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
    vi.spyOn(backend, "mirrorPreview").mockResolvedValue(THREE);
    vi.spyOn(backend, "mirrorSetScope").mockRejectedValue(
      new Error("the library is locked"),
    );
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(
      await screen.findByRole("button", { name: /Check the server/ }),
    );
    await user.click(await screen.findByLabelText("Rollers"));
    await waitFor(() =>
      expect(screen.getByLabelText("Rollers")).not.toBeChecked(),
    );
    expect(screen.getByLabelText("Dubs")).toBeChecked();
    expect(screen.getAllByRole("checkbox")).toHaveLength(3);
    expect(
      useToasts
        .getState()
        .toasts.map((t) => t.message)
        .join(" "),
    ).toContain("the library is locked");
    expect(screen.getByRole("button", { name: /Mirror now/ })).toBeEnabled();
  });

  it("says when a chosen Vibe is no longer on the server", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
    vi.spyOn(backend, "mirrorPreview").mockResolvedValue({
      ...PREVIEW,
      plan: { ...PREVIEW.plan, missing_vibes: ["dubs"] },
      server_vibes: [{ slug: "rollers", path: "Rollers" }],
    });
    const run = vi.spyOn(backend, "mirrorRun").mockResolvedValue({
      ...REPORT,
      missing_vibes: ["dubs"],
    });
    vi.spyOn(backend, "listTracks").mockResolvedValue([]);
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(
      await screen.findByRole("button", { name: /Check the server/ }),
    );
    const section = await screen.findByRole("region", {
      name: "Vibes the server no longer has",
    });
    expect(section).toHaveTextContent(
      "Dubs is no longer on the server, so nothing is mirrored for it.",
    );

    await user.click(screen.getByRole("button", { name: /Mirror now/ }));
    await waitFor(() => expect(run).toHaveBeenCalled());
    await waitFor(() =>
      expect(
        useToasts
          .getState()
          .toasts.map((t) => t.message)
          .join(" "),
      ).toContain("Dubs is no longer on the server"),
    );
  });

  it("says why a pass ended early", async () => {
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
    vi.spyOn(backend, "mirrorRun").mockResolvedValue({
      ...REPORT,
      downloaded: 3,
      failed: [{ remote_track_id: 4, file_name: "d.flac", reason: "gone" }],
      stopped:
        "The server isn't answering. Check that it is on and reachable, then mirror again.",
    });
    vi.spyOn(backend, "listTracks").mockResolvedValue([]);
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(await screen.findByRole("button", { name: /Mirror now/ }));
    await waitFor(() =>
      expect(
        useToasts
          .getState()
          .toasts.map((t) => t.message)
          .join(" "),
      ).toContain("Downloaded 3 tracks"),
    );
    const message = useToasts
      .getState()
      .toasts.map((t) => t.message)
      .join(" ");
    expect(message).toContain("Stopped: The server isn't answering.");
  });

  describe("Reconnect", () => {
    it("changes the address without a code", async () => {
      vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
      const reconnect = vi
        .spyOn(backend, "mirrorReconnect")
        .mockResolvedValue(STATUS);
      const user = userEvent.setup();
      render(<MirrorCard />);
      await user.click(
        await screen.findByRole("button", { name: "Reconnect" }),
      );
      const address = screen.getByLabelText("New server address");
      expect(address).toHaveValue("https://pi.example.ts.net");
      await user.clear(address);
      await user.type(address, "http://192.168.1.50:4243");
      await user.click(screen.getByRole("button", { name: "Save address" }));
      expect(reconnect).toHaveBeenCalledWith(
        "pi-1",
        ["http://192.168.1.50:4243"],
        null,
      );
      await waitFor(() =>
        expect(screen.queryByLabelText("New server address")).toBeNull(),
      );
    });

    it("pairs again from a pasted link for this server", async () => {
      vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
      const reconnect = vi
        .spyOn(backend, "mirrorReconnect")
        .mockResolvedValue(STATUS);
      const user = userEvent.setup();
      render(<MirrorCard />);
      await user.click(
        await screen.findByRole("button", { name: "Reconnect" }),
      );
      const address = screen.getByLabelText("New server address");
      await user.clear(address);
      await user.click(address);
      await user.paste(
        "overtone://pair?host=pi-1&code=654321&url=pi.local:4242",
      );
      expect(address).toHaveValue("pi.local:4242");
      expect(screen.getByLabelText("New pairing code")).toHaveValue("654321");
      await user.click(screen.getByRole("button", { name: "Pair again" }));
      expect(reconnect).toHaveBeenCalledWith(
        "pi-1",
        ["pi.local:4242"],
        "654321",
      );
    });

    it("refuses a pairing link for another server", async () => {
      vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
      const reconnect = vi.spyOn(backend, "mirrorReconnect");
      const user = userEvent.setup();
      render(<MirrorCard />);
      await user.click(
        await screen.findByRole("button", { name: "Reconnect" }),
      );
      const address = screen.getByLabelText("New server address");
      await user.click(address);
      await user.paste(
        "overtone://pair?host=someone-else&code=654321&url=pi.local:4242",
      );
      expect(screen.getByRole("alert")).toHaveTextContent(
        "That pairing link is for another server, not Home server.",
      );
      expect(address).toHaveValue("https://pi.example.ts.net");
      expect(screen.getByLabelText("New pairing code")).toHaveValue("");
      expect(reconnect).not.toHaveBeenCalled();
    });

    it("shows what went wrong and keeps the form open", async () => {
      vi.spyOn(backend, "mirrorStatus").mockResolvedValue([STATUS]);
      vi.spyOn(backend, "mirrorReconnect").mockRejectedValue({
        code: "io",
        message: "http://x:1 is another server, not Home server.",
      });
      const user = userEvent.setup();
      render(<MirrorCard />);
      await user.click(
        await screen.findByRole("button", { name: "Reconnect" }),
      );
      await user.click(screen.getByRole("button", { name: "Save address" }));
      await waitFor(() =>
        expect(
          useToasts
            .getState()
            .toasts.map((t) => t.message)
            .join(" "),
        ).toContain("another server"),
      );
      expect(screen.getByLabelText("New server address")).toBeInTheDocument();
    });
  });
});
