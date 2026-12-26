import { act, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  FieldValue,
  MetadataSuggestion,
  TrackDetails,
} from "../lib/types";
import { backend, resetBackend } from "../test/backendMock";
import { setView } from "../store/ui";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(async () => "/Volumes/USB"),
}));

beforeEach(() => {
  resetBackend();
  resetStores();
});

const field = (overrides: Partial<FieldValue>): FieldValue => ({
  field: "label",
  value: null,
  source: "file",
  provider: null,
  provider_ref: null,
  set_at: null,
  file_value: null,
  ...overrides,
});

const suggestion = (
  overrides: Partial<MetadataSuggestion>,
): MetadataSuggestion => ({
  id: 7,
  track_id: 2,
  field: "label",
  value: "Hospital Records",
  provider: "musicbrainz",
  provider_ref: null,
  confidence: 0.9,
  fetched_at: 0,
  status: "pending",
  decided_at: null,
  current: field({}),
  ...overrides,
});

function details(trackId: number, extra: Partial<TrackDetails>): TrackDetails {
  return {
    track_id: trackId,
    fields: [field({ field: "title", value: "Bravo" })],
    suggestions: [],
    loudness: null,
    integrity: null,
    import_check: null,
    conversion: null,
    unwritten: [],
    restorable: false,
    ...extra,
  };
}

const inspector = () =>
  screen.getByRole("complementary", { name: "Inspector" });

async function openFirstReviewTrack() {
  const app = await renderApp();
  await app.user.click(screen.getByRole("button", { name: /^Needs review/ }));
  return app;
}

describe("Track details", () => {
  it("shows each value's source and lets the DJ accept a suggestion", async () => {
    backend.trackDetails.mockImplementation(async (id: number) =>
      details(id, {
        fields: [
          field({ field: "title", value: "Bravo" }),
          field({
            field: "album",
            value: "Mine",
            source: "user",
            file_value: "Theirs",
          }),
        ],
        suggestions: [suggestion({ track_id: id })],
      }),
    );
    backend.acceptSuggestion.mockResolvedValue(
      field({
        value: "Hospital Records",
        source: "lookup",
        provider: "musicbrainz",
      }),
    );
    const { user } = await openFirstReviewTrack();
    const metadata = await within(inspector()).findByRole("region", {
      name: "Metadata",
    });
    expect(within(metadata).getByText("you")).toBeInTheDocument();
    expect(
      within(metadata).getByRole("button", { name: "Revert" }),
    ).toBeInTheDocument();

    const suggestions = within(inspector()).getByRole("region", {
      name: "Suggestions",
    });
    expect(
      within(suggestions).getByText(/Hospital Records/),
    ).toBeInTheDocument();
    await user.click(
      within(suggestions).getByRole("button", { name: "Accept" }),
    );
    expect(backend.acceptSuggestion).toHaveBeenCalledWith(7, false);
  });

  it("asks to replace when a suggestion would overwrite a value", async () => {
    backend.trackDetails.mockImplementation(async (id: number) =>
      details(id, {
        suggestions: [
          suggestion({
            track_id: id,
            current: field({ value: "Mine", source: "user" }),
          }),
        ],
      }),
    );
    backend.acceptSuggestion.mockResolvedValue(field({}));
    const { user } = await openFirstReviewTrack();
    const suggestions = await within(inspector()).findByRole("region", {
      name: "Suggestions",
    });
    expect(
      await within(suggestions).findByText(/Would replace Mine/),
    ).toBeInTheDocument();
    await user.click(
      within(suggestions).getByRole("button", { name: "Replace" }),
    );
    expect(backend.acceptSuggestion).toHaveBeenCalledWith(7, true);
  });

  it("edits a field as the DJ's own value", async () => {
    backend.trackDetails.mockImplementation(async (id: number) =>
      details(id, { fields: [field({ field: "label", value: "Old" })] }),
    );
    backend.setTrackField.mockResolvedValue(
      field({ value: "New", source: "user" }),
    );
    const { user } = await openFirstReviewTrack();
    const metadata = await within(inspector()).findByRole("region", {
      name: "Metadata",
    });
    await user.click(
      await within(metadata).findByRole("button", { name: "Edit" }),
    );
    const input = within(metadata).getByRole("textbox", { name: "Label" });
    await user.clear(input);
    await user.type(input, "New{Enter}");
    expect(backend.setTrackField).toHaveBeenCalledWith(2, "label", "New");
  });

  it("shows loudness and flags decode errors in the music", async () => {
    backend.trackDetails.mockImplementation(async (id: number) =>
      details(id, {
        loudness: {
          integrated_lufs: -7.4,
          loudness_range_lu: 4,
          true_peak_dbtp: 0.6,
          sample_peak_dbfs: -0.1,
          clipped_runs: 12,
          leading_silence_ms: 1800,
        },
        integrity: {
          track_id: id,
          clean: false,
          edge_only: false,
          errors: ["[flac] invalid sync code"],
          error_count: 4,
          file_modified_at: 0,
          ffmpeg_version: "9.1",
          checked_at: 0,
        },
      }),
    );
    await openFirstReviewTrack();
    const sound = await within(inspector()).findByRole("region", {
      name: "Sound",
    });
    await waitFor(() =>
      expect(within(sound).getByText("-7.4 LUFS")).toBeInTheDocument(),
    );
    expect(within(sound).getByText("12 runs")).toBeInTheDocument();
    expect(
      within(sound).getByText(/1.8 s before the music/),
    ).toBeInTheDocument();
    expect(
      within(sound).getByText(/4 decode errors in the music/),
    ).toBeInTheDocument();
  });
});

describe("Track details after a job", () => {
  it("reloads the panel when a lookup finishes", async () => {
    let calls = 0;
    backend.trackDetails.mockImplementation(async (id: number) => {
      calls += 1;
      return details(id, {
        suggestions: calls > 1 ? [suggestion({ track_id: id })] : [],
      });
    });
    backend.lookupTracks.mockResolvedValue({
      looked_up: 1,
      matched: 1,
      suggestions_added: 1,
      providers: ["musicbrainz"],
      disabled: [],
      failures: [],
      cancelled: false,
    });
    const { user } = await openFirstReviewTrack();
    const suggestions = await within(inspector()).findByRole("region", {
      name: "Suggestions",
    });
    await user.click(
      await within(suggestions).findByRole("button", {
        name: "Look this track up",
      }),
    );
    expect(
      await within(suggestions).findByText(/Hospital Records/),
    ).toBeInTheDocument();
  });
});

describe("Writing values into the file", () => {
  it("previews, confirms, and writes, then offers to restore", async () => {
    let written = false;
    backend.trackDetails.mockImplementation(async (id: number) =>
      details(id, {
        fields: [
          field({
            field: "label",
            value: "Hospital",
            source: "user",
            file_value: written ? "Hospital" : "Old",
          }),
        ],
        unwritten: written ? [] : ["label"],
        restorable: written,
      }),
    );
    backend.planTagWrites.mockResolvedValue([
      {
        track_id: 2,
        path: "/m/b.mp3",
        changes: [
          { field: "label", before: "Old", after: "Hospital", note: null },
          {
            field: "bpm",
            before: "174",
            after: "173.5",
            note: "tmpo, the whole-number BPM item, gets 174",
          },
        ],
      },
    ]);
    backend.writeTags.mockImplementation(async () => {
      written = true;
      return { written: [2], unchanged: [], failed: [] };
    });
    const { user } = await openFirstReviewTrack();
    const metadata = await within(inspector()).findByRole("region", {
      name: "Metadata",
    });
    expect(
      await within(metadata).findByLabelText("Not in the file yet"),
    ).toBeInTheDocument();
    await user.click(
      within(metadata).getByRole("button", { name: "Write to file…" }),
    );
    const dialog = await screen.findByRole("alertdialog");
    expect(
      within(dialog).getByText(/Label: Old → Hospital/),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText(
        /BPM: 174 → 173\.5 \(tmpo, the whole-number BPM item, gets 174\)/,
      ),
    ).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Write" }));
    await waitFor(() =>
      expect(backend.writeTags).toHaveBeenCalledWith([2], expect.any(Function)),
    );
    expect(
      await within(metadata).findByRole("button", {
        name: "Restore the file's original values…",
      }),
    ).toBeInTheDocument();
    expect(
      within(metadata).queryByLabelText("Not in the file yet"),
    ).not.toBeInTheDocument();
  });

  it("lists import findings and repairs after confirming", async () => {
    backend.trackDetails.mockImplementation(async (id: number) =>
      details(id, {
        import_check: {
          track_id: id,
          findings: [
            {
              issue: "tag_before_flac",
              detail: "an ID3v2 tag (42 bytes) in front of the FLAC stream",
              repairable: true,
            },
            {
              issue: "large_artwork",
              detail: "a 6.4 MB embedded picture",
              repairable: false,
            },
          ],
          file_modified_at: 0,
          checker_version: 1,
          checked_at: 0,
        },
      }),
    );
    backend.planRepair.mockResolvedValue({
      planned: [
        {
          track_id: 1,
          source: "/m/a.flac",
          output: "/m/a (repaired).flac",
          fixes: ["tag_before_flac"],
          dropped: ["TIT2"],
        },
      ],
      repaired: [],
      skipped: [],
      failures: [],
      written: false,
    });
    backend.repairTracks.mockResolvedValue({
      planned: [],
      repaired: [1],
      skipped: [],
      failures: [],
      written: true,
    });
    const { user } = await openFirstReviewTrack();
    const findings = await within(inspector()).findByLabelText("Import check");
    expect(
      within(findings).getByText(/in front of the FLAC stream/),
    ).toBeInTheDocument();
    expect(
      within(findings).getByText(/6.4 MB embedded picture/),
    ).toBeInTheDocument();
    await user.click(within(findings).getByRole("button", { name: "Repair…" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(
      within(dialog).getByText(/a \(repaired\)\.flac/),
    ).toBeInTheDocument();
    expect(within(dialog).getByText(/Left out: TIT2/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Repair" }));
    await waitFor(() => expect(backend.repairTracks).toHaveBeenCalledTimes(1));
  });
});

describe("switching tracks", () => {
  it("drops a half-typed edit instead of carrying it to the next track", async () => {
    backend.trackDetails.mockImplementation(async (id: number) =>
      details(id, {
        fields: [field({ field: "label", value: `Label ${id}` })],
      }),
    );
    const { user } = await openFirstReviewTrack();
    const queue = screen.getByRole("grid", { name: "Needs review" });
    const row = (name: RegExp) => within(queue).getByRole("row", { name });
    await user.click(row(/Charlie/));
    await within(inspector()).findByText("Label 3");
    await user.click(row(/Bravo/));
    await within(inspector()).findByText("Label 2");

    await user.click(within(inspector()).getByRole("button", { name: "Edit" }));
    await user.type(within(inspector()).getByRole("textbox"), "Half");
    await user.click(row(/Charlie/));
    expect(await within(inspector()).findByText("Label 3")).toBeInTheDocument();
    expect(within(inspector()).queryByRole("textbox")).not.toBeInTheDocument();
    expect(backend.setTrackField).not.toHaveBeenCalled();
  });
});

describe("an unsaved field", () => {
  const label = () => within(inspector()).queryByRole("textbox");

  it("waits while another view or track is showing", async () => {
    backend.trackDetails.mockImplementation(async (id: number) =>
      details(id, {
        fields: [field({ field: "label", value: `Label ${id}` })],
      }),
    );
    const { user } = await openFirstReviewTrack();
    await user.click(
      await within(inspector()).findByRole("button", { name: "Edit" }),
    );
    await user.clear(label()!);
    await user.type(label()!, "Half typed");

    // As ⌘ 3 does in the middle of a word.
    act(() => setView("sync"));
    act(() => setView("review"));
    expect(label()).toHaveValue("Half typed");
    expect(label()).not.toHaveFocus();
    await user.click(screen.getByRole("row", { name: /Charlie/ }));
    await within(inspector()).findByText("Label 3");
    expect(label()).toBeNull();
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    expect(label()).toHaveValue("Half typed");

    await user.type(label()!, "{Escape}");
    expect(label()).toBeNull();
    act(() => setView("sync"));
    act(() => setView("review"));
    expect(label()).toBeNull();
    expect(backend.setTrackField).not.toHaveBeenCalled();
  });
});

describe("discarding a converted copy", () => {
  it("asks first and shows why it failed", async () => {
    backend.trackDetails.mockImplementation(async (id: number) =>
      details(id, {
        conversion: { output_path: "/music/Bravo.flac" },
      } as Partial<TrackDetails>),
    );
    backend.discardConversion.mockRejectedValueOnce(new Error("disk is full"));
    const { user } = await openFirstReviewTrack();
    const discard = await within(inspector()).findByRole("button", {
      name: "Discard the copy",
    });
    await user.click(discard);
    expect(backend.discardConversion).not.toHaveBeenCalled();
    const dialog = screen.getByRole("alertdialog");
    await user.click(within(dialog).getByRole("button", { name: "Discard" }));
    expect(backend.discardConversion).toHaveBeenCalledWith(2);
    expect(await screen.findByText(/disk is full/)).toBeInTheDocument();
  });
});
