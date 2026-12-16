import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { backend } from "../lib/backend";
import * as platform from "../lib/platform";
import type { MirrorPreview, MirrorStatus } from "../lib/types";
import { useConfirm } from "../store/confirm";
import { useLibrary } from "../store/library";
import { useToasts } from "../store/toasts";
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
  },
  linked: 18,
  superseded: [],
  gone: [],
};

const PREVIEW: MirrorPreview = {
  plan: {
    link: [],
    download: [
      {
        remote_track_id: 1,
        file_name: "New.flac",
        file_size: 50 * 1024 * 1024,
        audio_hash: "h",
      },
    ],
    superseded: [],
    gone: [],
    back: [],
    unmatched: [],
    already: 18,
  },
  download_bytes: 50 * 1024 * 1024,
  free_bytes: 10 * 1024 * 1024 * 1024,
  server_vibes: [
    { slug: "dubs", path: "Dubs" },
    { slug: "rollers", path: "Rollers" },
  ],
};

const REPORT = {
  linked: 0,
  downloaded: 1,
  superseded: 0,
  gone: 0,
  failed: [],
  out_of_space: false,
  cancelled: false,
  bytes_downloaded: 50 * 1024 * 1024,
};

describe("MirrorCard", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.spyOn(platform, "isAndroid").mockReturnValue(false);
    useToasts.setState({ toasts: [] });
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
      free_bytes: 1024,
    });
    const user = userEvent.setup();
    render(<MirrorCard />);
    await user.click(
      await screen.findByRole("button", { name: /Check the server/ }),
    );
    expect(await screen.findByRole("status")).toHaveTextContent("does not fit");
    expect(screen.getByRole("button", { name: /Mirror now/ })).toBeDisabled();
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

  it("is not shown on a phone", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    vi.spyOn(backend, "mirrorStatus").mockResolvedValue([]);
    const { container } = render(<MirrorCard />);
    await waitFor(() => expect(backend.mirrorStatus).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });
});
