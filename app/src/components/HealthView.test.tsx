import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { backend, resetBackend } from "../test/backendMock";
import { resetUi, setView, useUi } from "../store/ui";
import { HealthView } from "./HealthView";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetUi();
  setView("health");
  const report = {
    captured_at: 1700000000000,
    findings: [
      {
        id: "a",
        category: "audio",
        severity: "warning",
        title: "Audio issue",
        subject: "Track A",
        detail: "Listen",
        path: null,
        track_id: 1,
        vibe_id: null,
        action: "quality",
        dismissed: false,
      },
      {
        id: "b",
        category: "metadata",
        severity: "notice",
        title: "Missing artist",
        subject: "Track B",
        detail: "Add artist",
        path: null,
        track_id: 2,
        vibe_id: null,
        action: "metadata",
        dismissed: false,
      },
      {
        id: "c",
        category: "audio",
        severity: "error",
        title: "Old issue",
        subject: "Track C",
        detail: "Review",
        path: null,
        track_id: 3,
        vibe_id: null,
        action: "quality",
        dismissed: true,
      },
    ],
    snapshots: [
      {
        captured_at: 1700000000000,
        counts: [{ category: "audio", open: 1, dismissed: 1 }],
      },
    ],
  } satisfies Awaited<ReturnType<typeof backend.libraryHealth>>;
  backend.libraryHealth.mockImplementation(async () => structuredClone(report));
  backend.reviewLibraryHealth.mockImplementation(async (ids, dismissed) => {
    report.findings = report.findings.map((finding) =>
      ids.includes(finding.id) ? { ...finding, dismissed } : finding,
    );
  });
});

describe("Library health", () => {
  it("limits bulk dismissal to filtered findings and restores dismissed findings", async () => {
    render(<HealthView />);
    await screen.findByText("Track A");
    fireEvent.change(screen.getByLabelText("Category"), {
      target: { value: "audio" },
    });
    fireEvent.click(screen.getByLabelText("Select shown"));
    fireEvent.click(screen.getByRole("button", { name: "Dismiss selected" }));
    await waitFor(() =>
      expect(backend.reviewLibraryHealth).toHaveBeenCalledWith(["a"], true),
    );
    await waitFor(() =>
      expect(screen.queryByText("Track A")).not.toBeInTheDocument(),
    );
    fireEvent.change(screen.getByLabelText("Status"), {
      target: { value: "dismissed" },
    });
    fireEvent.click(screen.getByLabelText("Select Old issue: Track C"));
    fireEvent.click(screen.getByRole("button", { name: "Restore selected" }));
    await waitFor(() =>
      expect(backend.reviewLibraryHealth).toHaveBeenCalledWith(["c"], false),
    );
    expect(
      within(screen.getByRole("region", { name: "Health history" })).getByText(
        "1 open · 1 dismissed",
      ),
    ).toBeInTheDocument();
  });

  it("opens the related track and refreshes on request", async () => {
    render(<HealthView />);
    await screen.findByText("Track A");
    fireEvent.click(
      screen.getAllByRole("button", { name: "Inspect track" })[0],
    );
    expect(useUi.getState()).toMatchObject({
      view: "inspect",
      inspectedTrackId: 1,
      inspectReturnView: "health",
    });
    fireEvent.click(screen.getByRole("button", { name: "Refresh health" }));
    await waitFor(() =>
      expect(backend.libraryHealth).toHaveBeenCalledWith(true),
    );
  });
});
