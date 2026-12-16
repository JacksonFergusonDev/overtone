import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { backend } from "../lib/backend";
import * as platform from "../lib/platform";
import { AndroidUpdateCard } from "./AndroidUpdateSettings";

describe("AndroidUpdateCard", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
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
          "https://github.com/JacksonFergusonDev/overtone/releases/download/android-latest/overtone-aarch64.apk",
        apk_sha256: "a".repeat(64),
        apk_size: 40 * 1024 * 1024,
      },
      update_available: true,
    });
    vi.spyOn(backend, "androidUpdateDownload").mockResolvedValue(
      "/data/cache/updates/overtone-aarch64.apk",
    );
    const installSpy = vi
      .spyOn(platform, "installAndroidApk")
      .mockReturnValue({ status: "launched" });

    const user = userEvent.setup();
    render(<AndroidUpdateCard />);

    await user.click(screen.getByRole("button", { name: /Check for update/i }));
    await waitFor(() =>
      expect(screen.getByText("Update available")).toBeInTheDocument(),
    );

    await user.click(
      screen.getByRole("button", { name: /Download & install/i }),
    );
    await waitFor(() =>
      expect(installSpy).toHaveBeenCalledWith(
        "/data/cache/updates/overtone-aarch64.apk",
      ),
    );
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
          "https://github.com/JacksonFergusonDev/overtone/releases/download/android-latest/overtone-aarch64.apk",
        apk_sha256: "a".repeat(64),
        apk_size: 40 * 1024 * 1024,
      },
      update_available: true,
    });
    const downloadSpy = vi
      .spyOn(backend, "androidUpdateDownload")
      .mockResolvedValue("/data/cache/updates/overtone-aarch64.apk");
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
});
