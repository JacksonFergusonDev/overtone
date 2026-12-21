import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { backend } from "../lib/backend";
import * as platform from "../lib/platform";
import type { AndroidUpdateManifest } from "../lib/types";
import { useToasts } from "../store/toasts";
import { AndroidUpdateCard } from "./AndroidUpdateSettings";

function manifest(version_code: number, sha: string): AndroidUpdateManifest {
  return {
    version_code,
    commit_sha: sha,
    built_at: "2026-12-16T18:00:00Z",
    apk_url: `https://github.com/JacksonFergusonDev/overtone/releases/download/android-${version_code}/overtone-aarch64-${version_code}.apk`,
    apk_sha256: sha.padEnd(64, "0"),
    apk_size: 40 * 1024 * 1024,
  };
}

function status(latest: AndroidUpdateManifest) {
  return {
    current_version_code: 1000,
    current_commit_sha: null,
    latest,
    update_available: true,
  };
}

const APK_PATH = "/data/cache/updates/overtone-aarch64.apk";

describe("AndroidUpdateCard", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    useToasts.setState({ toasts: [] });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("renders nothing on desktop", () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(false);
    const { container } = render(<AndroidUpdateCard />);
    expect(container.firstChild).toBeNull();
  });

  it("checks for updates, downloads the APK, and launches the Android installer", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    vi.spyOn(backend, "androidUpdateCheck").mockResolvedValue({
      current_version_code: 1000,
      current_commit_sha: "1111111",
      latest: {
        version_code: 10042,
        commit_sha: "abcdef1234567",
        built_at: "2026-12-16T18:00:00Z",
        apk_url:
          "https://github.com/JacksonFergusonDev/overtone/releases/download/android-10042/overtone-aarch64-10042.apk",
        apk_sha256: "a".repeat(64),
        apk_size: 40 * 1024 * 1024,
      },
      update_available: true,
    });
    vi.spyOn(backend, "androidUpdateDownload").mockResolvedValue({
      path: APK_PATH,
      manifest: manifest(10042, "abcdef1234567"),
    });
    const installSpy = vi.fn(() => "launched");
    const bridge = { installApk: installSpy };
    vi.stubGlobal("OvertoneAndroid", bridge);

    const user = userEvent.setup();
    render(<AndroidUpdateCard />);

    await user.click(screen.getByRole("button", { name: /Check for update/i }));
    await waitFor(() =>
      expect(screen.getByText("Update available")).toBeInTheDocument(),
    );

    await user.click(
      screen.getByRole("button", { name: /Download & install/i }),
    );
    await waitFor(() => expect(installSpy).toHaveBeenCalledWith(APK_PATH));
    expect(installSpy.mock.contexts[0]).toBe(bridge);
  });

  it("prompts for install permission without re-downloading on retry", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    vi.spyOn(backend, "androidUpdateCheck").mockResolvedValue({
      current_version_code: 1000,
      current_commit_sha: null,
      latest: {
        version_code: 10042,
        commit_sha: "abcdef1234567",
        built_at: "2026-12-16T18:00:00Z",
        apk_url:
          "https://github.com/JacksonFergusonDev/overtone/releases/download/android-10042/overtone-aarch64-10042.apk",
        apk_sha256: "a".repeat(64),
        apk_size: 40 * 1024 * 1024,
      },
      update_available: true,
    });
    const downloadSpy = vi
      .spyOn(backend, "androidUpdateDownload")
      .mockResolvedValue({
        path: APK_PATH,
        manifest: manifest(10042, "abcdef1234567"),
      });
    const installSpy = vi
      .spyOn(platform, "installAndroidApk")
      .mockReturnValueOnce({ status: "needs_permission" })
      .mockReturnValueOnce({ status: "launched" });

    const user = userEvent.setup();
    render(<AndroidUpdateCard />);

    await user.click(screen.getByRole("button", { name: /Check for update/i }));
    await user.click(
      await screen.findByRole("button", { name: /Download & install/i }),
    );
    await waitFor(() =>
      expect(screen.getByText(/Allow from this source/i)).toBeInTheDocument(),
    );

    await user.click(screen.getByRole("button", { name: /Install update/i }));
    expect(downloadSpy).toHaveBeenCalledTimes(1);
    expect(installSpy).toHaveBeenCalledTimes(2);
  });

  it("reports bridge errors as installer failures and retries the downloaded APK", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    const latest = manifest(10042, "aaaa");
    vi.spyOn(backend, "androidUpdateCheck").mockResolvedValue(status(latest));
    const downloadSpy = vi
      .spyOn(backend, "androidUpdateDownload")
      .mockResolvedValue({
        path: APK_PATH,
        manifest: latest,
      });
    const installSpy = vi
      .fn()
      .mockImplementationOnce(() => {
        throw new Error("Java bridge unavailable");
      })
      .mockReturnValueOnce("launched");
    vi.stubGlobal("OvertoneAndroid", { installApk: installSpy });

    const user = userEvent.setup();
    render(<AndroidUpdateCard />);

    await user.click(screen.getByRole("button", { name: /Check for update/i }));
    await user.click(
      await screen.findByRole("button", { name: /Download & install/i }),
    );
    expect(useToasts.getState().toasts.at(-1)?.message).toBe(
      "Couldn't open installer: Java bridge unavailable",
    );

    await user.click(screen.getByRole("button", { name: /Install update/i }));
    expect(downloadSpy).toHaveBeenCalledOnce();
    expect(installSpy).toHaveBeenCalledTimes(2);
  });

  it("downloads again when a newer build appears after a download", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    vi.spyOn(backend, "androidUpdateCheck")
      .mockResolvedValueOnce(status(manifest(10042, "aaaa")))
      .mockResolvedValueOnce(status(manifest(10043, "bbbb")));
    const downloadSpy = vi
      .spyOn(backend, "androidUpdateDownload")
      .mockResolvedValueOnce({
        path: APK_PATH,
        manifest: manifest(10042, "aaaa"),
      })
      .mockResolvedValueOnce({
        path: APK_PATH,
        manifest: manifest(10043, "bbbb"),
      });
    vi.spyOn(platform, "installAndroidApk").mockReturnValue({
      status: "needs_permission",
    });

    const user = userEvent.setup();
    render(<AndroidUpdateCard />);

    await user.click(screen.getByRole("button", { name: /Check for update/i }));
    await user.click(
      await screen.findByRole("button", { name: /Download & install/i }),
    );
    await screen.findByRole("button", { name: /Install update/i });

    await user.click(screen.getByRole("button", { name: /Check for update/i }));
    await user.click(
      await screen.findByRole("button", { name: /Download & install/i }),
    );
    await waitFor(() => expect(downloadSpy).toHaveBeenCalledTimes(2));
  });
});
