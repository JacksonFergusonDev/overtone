import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { backend } from "../lib/backend";
import * as platform from "../lib/platform";
import { useLibrary } from "../store/library";
import { useUi } from "../store/ui";
import { CompanionCard } from "./CompanionSettings";

describe("CompanionCard", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    useUi.setState({ view: "settings" });
    useLibrary.setState({ vibes: [] });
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
          },
        ],
      });
    const pairSpy = vi.spyOn(backend, "companionPair").mockResolvedValue({
      host_id: "mac-1",
      ops_pushed: 0,
      ops_skipped: 0,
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
      expect(screen.getByLabelText("Mac address")).toBeInTheDocument(),
    );

    await user.type(
      screen.getByLabelText("Mac address"),
      "http://192.168.1.42:4242",
    );
    await user.type(screen.getByLabelText("6-digit pairing code"), "654321");
    await user.click(screen.getByRole("button", { name: /Pair and sync/i }));

    await waitFor(() =>
      expect(pairSpy).toHaveBeenCalledWith(
        "http://192.168.1.42:4242",
        "654321",
        "Android Phone",
      ),
    );
    await waitFor(() =>
      expect(screen.getByText("Jackson's MacBook Air")).toBeInTheDocument(),
    );
    expect(statusSpy).toHaveBeenCalledTimes(2);
  });
});
