import { screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BackupStatus } from "../bindings/BackupStatus";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

const backupStatus: BackupStatus = {
  directory: "/Overtone/library.sqlite.backups",
  policy: { max_snapshots: 20, max_bytes: 2147483648 },
  snapshots: [
    {
      id: "saved",
      created_at: 1790000000000,
      reason: "manual",
      bytes: 1048576,
    },
  ],
};

beforeEach(() => {
  resetBackend();
  resetStores();
  backend.libraryBackupStatus.mockResolvedValue(backupStatus);
});

describe("Library backups", () => {
  it("previews the snapshot and sends only the change the user selected", async () => {
    backend.previewLibraryRecovery.mockResolvedValue([
      {
        id: "vibe",
        kind: "vibe",
        label: "Warmup",
        track_path: null,
        snapshot: "Warmup",
        current: "Late Night",
        unavailable: null,
      },
      {
        id: "unavailable",
        kind: "review",
        label: "Quality review",
        track_path: "/Music/gone.flac",
        snapshot: "verified_ok",
        current: null,
        unavailable: "A quality report is needed in both libraries",
      },
    ]);
    backend.recoverLibraryOrganization.mockResolvedValue({
      applied: 1,
      backup: backupStatus.snapshots[0],
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const card = within(
      screen.getByRole("region", { name: "Library backups" }),
    );
    await user.click(
      await card.findByRole("button", { name: "Compare with current library" }),
    );
    expect(
      card.getByRole("checkbox", { name: "Quality review" }),
    ).toBeDisabled();
    await user.click(card.getByRole("checkbox", { name: /Warmup/ }));
    await user.click(
      card.getByRole("button", { name: "Recover selected (1)" }),
    );
    await user.click(
      within(screen.getByRole("alertdialog")).getByRole("button", {
        name: "Recover changes",
      }),
    );
    expect(backend.recoverLibraryOrganization).toHaveBeenCalledWith("saved", [
      "vibe",
    ]);
    expect(await card.findByText("Recovered 1 change.")).toBeInTheDocument();
    await waitFor(() => expect(backend.listTracks).toHaveBeenCalledTimes(2));
  });

  it("shows before and after values in filtered change history", async () => {
    backend.libraryOrganizationHistory.mockResolvedValue([
      {
        id: 1,
        occurred_at: 1790000000000,
        kind: "override",
        label: "title",
        track_path: "/Music/track.flac",
        previous: null,
        current: '{"value":"A title","provider":"MusicBrainz"}',
      },
    ]);
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const card = within(
      screen.getByRole("region", { name: "Library backups" }),
    );
    await user.click(card.getByRole("button", { name: "Change history" }));
    expect(await card.findByText("A title (MusicBrainz)")).toBeInTheDocument();
    await user.selectOptions(
      card.getByRole("combobox", { name: "Change type" }),
      "override",
    );
    expect(backend.libraryOrganizationHistory).toHaveBeenLastCalledWith(
      undefined,
      "override",
    );
  });
});
