import { act, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SERATO_PLAN } from "../test/fixtures";
import { toggleVibe } from "../store/library";
import { useJobs } from "../store/jobs";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

const card = (name: string) => screen.getByRole("region", { name });

async function openSync(
  running = { serato: false, rekordbox: false, traktor: false },
) {
  backend.djAppsRunning.mockResolvedValue(running);
  backend.planSeratoSync.mockResolvedValue([SERATO_PLAN]);
  const app = await renderApp();
  await app.user.click(screen.getByRole("button", { name: "Sync" }));
  await screen.findByText(
    `Serato DJ: ${running.serato ? "Running" : "Closed"}`,
  );
  return app;
}

const TRAKTOR_PLAN = {
  collection: "/Docs/Traktor 4.1.0/collection.nml",
  traktor_version: "20",
  playlists: [{ path: ["Warmup"], track_count: 2 }],
  track_count: 2,
  skipped_tracks: [
    {
      track_id: 9,
      path: "/music/New One.flac",
      reason: "not in Traktor's collection",
    },
  ],
  changed: true,
  has_existing_folder: false,
};

describe("Sync view", () => {
  it("previews per-folder crate changes", async () => {
    const { user } = await openSync();
    const serato = card("Serato");
    const apply = within(serato).getByRole("button", { name: "Apply" });
    expect(apply).toBeDisabled();
    await user.click(within(serato).getByRole("button", { name: "Preview" }));
    expect(
      await within(serato).findByText("/Volumes/Music/_Serato_"),
    ).toBeInTheDocument();
    expect(
      within(serato).getByText("Create with 2 tracks"),
    ).toBeInTheDocument();
    expect(within(serato).getByText("Add 1, remove 2")).toBeInTheDocument();
    expect(within(serato).getByText("Delete (3 tracks)")).toBeInTheDocument();
    expect(within(serato).getByText(/1 added, 0 removed/)).toBeInTheDocument();
    expect(within(serato).getByText(/1 tracks skipped/)).toBeInTheDocument();
    expect(
      within(serato).getByText(/1 smart crate \(read-only/),
    ).toBeInTheDocument();
    expect(
      within(serato).getByText(/Fast: 1 rule, 14 tracks when last saved/),
    ).toBeInTheDocument();
    expect(
      within(serato).getByText("#dub is a prefix of #dubtechno"),
    ).toBeInTheDocument();
    expect(apply).toBeEnabled();
  });

  it("offers both orders for a crate reordered in Serato", async () => {
    const { user } = await openSync();
    const folder = "/Volumes/DJ Drive/_Serato_";
    const reorder = {
      block_id: 3,
      name: "Peak",
      filename: "Overtone%%Blocks%%Peak.crate",
      tracks: ["/Music/second.flac", "/Music/first.flac"],
      block_changed: true,
      keep_overtone: false,
    };
    const held = (keep_overtone: boolean) => ({
      ...SERATO_PLAN,
      serato_dir: folder,
      files: [
        {
          filename: reorder.filename,
          action: keep_overtone
            ? {
                action: "update" as const,
                added: 0,
                removed: 0,
                reordered: true,
              }
            : { action: "held" as const },
          track_count: 2,
        },
      ],
      neworder: { exists: true, added: [], removed: [] },
      reorders: [{ ...reorder, keep_overtone }],
    });
    backend.planSeratoSync.mockImplementation(async (_dir, keep) => [
      held(keep.length > 0),
    ]);
    const serato = card("Serato");
    const button = (name: string) =>
      within(serato).getByRole("button", { name });
    await user.click(button("Preview"));

    const box = await within(serato).findByRole("region", {
      name: "Reordered in Serato: Peak",
    });
    expect(within(box).getByText(/changed in Overtone too/)).toBeVisible();
    expect(
      within(box)
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual(["second.flac", "first.flac"]);
    // A library change doesn't take away what is being decided.
    await act(() => toggleVibe([1], 1));
    expect(box).toBeInTheDocument();
    // Nothing else to write, and it isn't up to date either.
    expect(button("Apply")).toBeDisabled();
    expect(within(serato).queryByText(/already up to date/)).toBeNull();

    await user.click(button("Keep Overtone's order"));
    expect(backend.planSeratoSync).toHaveBeenLastCalledWith(null, [
      { serato_dir: folder, block_id: 3, seen: reorder.tracks },
    ]);
    await waitFor(() => expect(button("Apply")).toBeEnabled());
    expect(button("Keep Overtone's order")).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    backend.takeSeratoOrder.mockImplementation(async () => {
      backend.planSeratoSync.mockResolvedValue([
        { ...SERATO_PLAN, files: [], neworder: held(false).neworder },
      ]);
      return {
        id: 3,
        name: "Peak",
        notes: "",
        tracks: [],
        created_at: 0,
        updated_at: 0,
      };
    });
    await user.click(button("Use Serato's order"));
    expect(backend.takeSeratoOrder).toHaveBeenCalledWith(
      null,
      folder,
      3,
      reorder.tracks,
    );
    expect(
      await within(serato).findByText("Serato is already up to date."),
    ).toBeVisible();
    expect(within(serato).queryByRole("region")).toBeNull();
  });

  it("asks before applying and shows the report", async () => {
    backend.applySeratoSync.mockResolvedValue({
      folders: [
        {
          serato_dir: "/Volumes/Music/_Serato_",
          report: {
            backup_dir: "/Volumes/Music/_Serato_/Overtone backups/1",
            created: ["a"],
            updated: ["b"],
            deleted: ["c"],
            unchanged: 0,
            neworder_written: true,
            held: [],
          },
        },
      ],
    });
    const { user } = await openSync();
    const serato = card("Serato");
    await user.click(within(serato).getByRole("button", { name: "Preview" }));
    await within(serato).findByText("Create with 2 tracks");
    await user.click(within(serato).getByRole("button", { name: "Apply" }));
    const dialog = screen.getByRole("alertdialog", {
      name: "Write Serato crates?",
    });
    await user.click(
      within(dialog).getByRole("button", { name: "Apply to Serato" }),
    );
    await waitFor(() =>
      expect(backend.applySeratoSync).toHaveBeenCalledWith(null, []),
    );
    expect(
      await within(serato).findByText(/1 created, 1 updated, 1 deleted/),
    ).toBeInTheDocument();
  });

  it("keeps Apply disabled while Serato is running", async () => {
    const { user } = await openSync({
      serato: true,
      rekordbox: false,
      traktor: false,
    });
    const serato = card("Serato");
    expect(
      within(serato).getByText(/Serato DJ is running/),
    ).toBeInTheDocument();
    await user.click(within(serato).getByRole("button", { name: "Preview" }));
    await within(serato).findByText("Create with 2 tracks");
    expect(
      within(serato).getByRole("button", { name: "Apply" }),
    ).toBeDisabled();
  });

  it("previews Comment changes before and after", async () => {
    backend.planTagMirror.mockResolvedValue([
      {
        track_id: 1,
        path: "/music/a.flac",
        before: "8A Energy 6",
        after: "8A Energy 6 #dubs",
      },
    ]);
    const { user } = await openSync();
    const tags = card("Comment tags");
    expect(
      within(tags).getByText(/writes to your audio files' Comment tags/),
    ).toBeInTheDocument();
    await user.click(within(tags).getByRole("button", { name: "Preview" }));
    expect(
      await within(tags).findByText("8A Energy 6 #dubs"),
    ).toBeInTheDocument();
    expect(within(tags).getByText("8A Energy 6")).toBeInTheDocument();
  });

  it("previews and exports the Rekordbox XML while Rekordbox runs", async () => {
    backend.planRekordboxExport.mockResolvedValue({
      path: "/data/rekordbox.xml",
      track_count: 3,
      playlist_count: 2,
      playlists: [
        { path: ["Dubs", "Dubs"], track_count: 1 },
        { path: ["Dubs", "Deep"], track_count: 2 },
      ],
      changed: true,
      exists: false,
    });
    backend.exportRekordboxXml.mockResolvedValue({
      path: "/data/rekordbox.xml",
      track_count: 3,
      playlist_count: 2,
      changed: true,
      backup_path: null,
      rekordbox_running: true,
    });
    const { user } = await openSync({
      serato: false,
      rekordbox: true,
      traktor: false,
    });
    const rekordbox = card("Rekordbox");
    await user.click(
      within(rekordbox).getByRole("button", { name: "Preview" }),
    );
    expect(
      await within(rekordbox).findByText("Dubs / Deep"),
    ).toBeInTheDocument();
    await user.click(within(rekordbox).getByRole("button", { name: "Export" }));
    const dialog = screen.getByRole("alertdialog", {
      name: "Write rekordbox.xml?",
    });
    await user.click(within(dialog).getByRole("button", { name: "Export" }));
    expect(
      await within(rekordbox).findByText(/running: import the file again/),
    ).toBeInTheDocument();
    expect(backend.exportRekordboxXml).toHaveBeenCalledWith(null);
  });

  it("lists Traktor tracks left out and blocks Apply while Traktor runs", async () => {
    backend.planTraktorSync.mockResolvedValue(TRAKTOR_PLAN);
    const { user } = await openSync({
      serato: false,
      rekordbox: false,
      traktor: true,
    });
    const traktor = card("Traktor");
    expect(within(traktor).getByText(/Traktor is running/)).toBeInTheDocument();
    await user.click(within(traktor).getByRole("button", { name: "Preview" }));
    expect(
      await within(traktor).findByText(
        /1 tracks aren't in Traktor's collection/,
      ),
    ).toBeInTheDocument();
    expect(within(traktor).getByText("New One.flac")).toBeInTheDocument();
    expect(
      within(traktor).getByText(/adds an Overtone folder/),
    ).toBeInTheDocument();
    expect(
      within(traktor).getByRole("button", { name: "Apply" }),
    ).toBeDisabled();
  });

  it("applies the Traktor sync after confirming", async () => {
    backend.planTraktorSync.mockResolvedValue(TRAKTOR_PLAN);
    backend.applyTraktorSync.mockResolvedValue({
      collection: TRAKTOR_PLAN.collection,
      playlist_count: 1,
      track_count: 2,
      skipped_tracks: TRAKTOR_PLAN.skipped_tracks,
      changed: true,
      backup_path: "/backups/traktor/1/collection.nml",
    });
    const { user } = await openSync();
    const traktor = card("Traktor");
    await user.click(within(traktor).getByRole("button", { name: "Preview" }));
    await within(traktor).findByText("Warmup");
    await user.click(within(traktor).getByRole("button", { name: "Apply" }));
    const dialog = screen.getByRole("alertdialog", {
      name: "Update Traktor's collection?",
    });
    await user.click(within(dialog).getByRole("button", { name: "Apply" }));
    expect(
      await within(traktor).findByText("/backups/traktor/1/collection.nml"),
    ).toBeInTheDocument();
    expect(backend.applyTraktorSync).toHaveBeenCalledWith(null);
  });

  it("previews My Tag changes and blocks Apply while rekordboxAgent runs", async () => {
    backend.planRekordboxTags.mockResolvedValue({
      db_path: "/Pioneer/rekordbox/master.db",
      create_category: true,
      tags: [
        {
          name: "Dubs/Deep",
          action: "create",
          track_count: 2,
          added: 2,
          removed: 0,
        },
        {
          name: "Warmup",
          action: "unchanged",
          track_count: 1,
          added: 0,
          removed: 0,
        },
      ],
      added: 2,
      removed: 0,
      skipped_tracks: ["/music/Not Imported.flac"],
      changed: true,
      rekordbox_running: false,
      agent_running: true,
    });
    const { user } = await openSync();
    const tags = card("Rekordbox My Tags");
    await user.click(within(tags).getByRole("button", { name: "Preview" }));
    expect(await within(tags).findByText("Dubs/Deep")).toBeInTheDocument();
    expect(within(tags).queryByText("Warmup")).not.toBeInTheDocument();
    expect(
      within(tags).getByText(/creates the Overtone category/),
    ).toBeInTheDocument();
    expect(within(tags).getByText("Not Imported.flac")).toBeInTheDocument();
    expect(
      within(tags).getByText(/rekordboxAgent is running/),
    ).toBeInTheDocument();
    expect(within(tags).getByRole("button", { name: "Apply" })).toBeDisabled();
  });
});

describe("applying after the library changed", () => {
  const change = (id: number) => ({
    track_id: id,
    path: `/music/${id}.flac`,
    before: null,
    after: `#vibe-${id}`,
  });

  it("shows the new Comment changes and waits for another click", async () => {
    backend.planTagMirror.mockResolvedValue([change(1)]);
    backend.applyTagMirror.mockResolvedValue({
      written: [1, 2],
      unchanged: [],
      failed: [],
    });
    const { user } = await openSync();
    const tags = card("Comment tags");
    await user.click(within(tags).getByRole("button", { name: "Preview" }));
    await within(tags).findByText("#vibe-1");

    backend.planTagMirror.mockResolvedValue([change(1), change(2)]);
    await user.click(within(tags).getByRole("button", { name: "Apply" }));
    expect(await within(tags).findByText("#vibe-2")).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(backend.applyTagMirror).not.toHaveBeenCalled();

    await user.click(within(tags).getByRole("button", { name: "Apply" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("in 2 audio files");
    await user.click(
      within(dialog).getByRole("button", { name: "Write tags" }),
    );
    await waitFor(() => expect(backend.applyTagMirror).toHaveBeenCalledOnce());
  });

  it.each([
    ["Serato", "planSeratoSync", "applySeratoSync", "Apply"],
    ["Traktor", "planTraktorSync", "applyTraktorSync", "Apply"],
  ] as const)(
    "previews %s again before writing",
    async (name, plan, apply, label) => {
      const { user } = await openSync();
      const [before, after] =
        name === "Serato"
          ? [[SERATO_PLAN], [{ ...SERATO_PLAN, warnings: ["New warning"] }]]
          : [TRAKTOR_PLAN, { ...TRAKTOR_PLAN, track_count: 99 }];
      backend[plan].mockResolvedValue(before);
      const target = card(name);
      await user.click(within(target).getByRole("button", { name: "Preview" }));
      const button = within(target).getByRole("button", { name: label });
      await waitFor(() => expect(button).toBeEnabled());
      backend[plan].mockResolvedValue(after);
      await user.click(button);
      expect(
        await within(target).findByText(/New warning|99 tracks/),
      ).toBeInTheDocument();
      expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
      expect(backend[apply]).not.toHaveBeenCalled();
    },
  );

  it("forgets that Comments were up to date once a vibe changes", async () => {
    const { user } = await openSync();
    const tags = card("Comment tags");
    await user.click(within(tags).getByRole("button", { name: "Preview" }));
    await within(tags).findByText("Every Comment already matches your vibes.");
    await act(async () => {
      await toggleVibe([1], 1);
    });
    expect(
      within(tags).queryByText("Every Comment already matches your vibes."),
    ).not.toBeInTheDocument();
  });

  it("waits for a background job before writing Comments", async () => {
    backend.planTagMirror.mockResolvedValue([change(1)]);
    const { user } = await openSync();
    const tags = card("Comment tags");
    await user.click(within(tags).getByRole("button", { name: "Preview" }));
    await within(tags).findByText("#vibe-1");
    const background = useJobs.getState().background;
    act(() =>
      useJobs.setState({
        background: { ...background, kind: "write", running: true },
      }),
    );
    expect(within(tags).getByRole("button", { name: "Apply" })).toBeDisabled();
    expect(
      within(tags).getByRole("button", { name: "Restore originals" }),
    ).toBeDisabled();
  });

  it("explains a job it didn't know about", async () => {
    backend.restoreComments.mockRejectedValue({
      code: "busy",
      message: "an audit is already running",
    });
    const { user } = await openSync();
    await user.click(
      within(card("Comment tags")).getByRole("button", {
        name: "Restore originals",
      }),
    );
    await user.click(screen.getByRole("button", { name: "Restore" }));
    expect(
      await screen.findByText(/Another background job is using your files/),
    ).toBeInTheDocument();
  });
});

const RUN = {
  id: 7,
  app: "rekordbox" as const,
  target: "/Pioneer/rekordbox/master.db",
  dry_run: false,
  status: "succeeded" as const,
  started_at: 1_700_000_000_000,
  finished_at: 1_700_000_001_000,
  backup_path: "/backups/rekordbox-db/1",
  summary: null,
};

const RESTORE = {
  run_id: 7,
  app: "rekordbox" as const,
  target: RUN.target,
  backup_path: RUN.backup_path,
  made_at: RUN.started_at,
  size_bytes: 3 * 1024 * 1024,
  changed: true,
  app_running: false,
  changes: [
    { name: "Dubs", action: "remove", tracks_now: 4, tracks_after: null },
  ],
  lost: ["Cue points and loops: 2 added"],
  lost_unknown: false,
  notes: ["The next sync writes them again."],
  token: "a",
};

const INTERRUPTED = {
  id: "1",
  app: "rekordbox" as const,
  target: RUN.target,
  started_at: RUN.started_at,
  restoring: false,
  state: "waiting_for_app" as const,
  message: "Quit Rekordbox, and Overtone will finish it.",
  backup_path: null,
  run_id: null,
  damaged: false,
};

describe("Restoring a backup", () => {
  async function openPreview(plan: object = RESTORE) {
    backend.syncHistory.mockResolvedValue([RUN]);
    backend.syncBackups.mockResolvedValue([
      { run_id: 7, size_bytes: 3 * 1024 * 1024, is_restore: false },
    ]);
    backend.planSyncRestore.mockResolvedValue(plan);
    const { user } = await openSync();
    const history = card("History");
    await user.click(
      await within(history).findByRole("button", {
        name: /Preview restoring the Rekordbox backup/,
      }),
    );
    const preview = await screen.findByRole("region", {
      name: "Restore preview",
    });
    return { user, preview };
  }

  it("shows what changes and what is lost, then restores that", async () => {
    const { user, preview } = await openPreview();
    expect(within(preview).getByText("Dubs")).toBeInTheDocument();
    expect(within(preview).getByText("Removed")).toBeInTheDocument();
    expect(
      within(preview).getByText("Cue points and loops: 2 added"),
    ).toBeInTheDocument();
    await user.click(within(preview).getByRole("button", { name: "Restore…" }));
    const dialog = await screen.findByRole("alertdialog", {
      name: "Restore this Rekordbox backup?",
    });
    expect(dialog).toHaveTextContent(/You lose .*Cue points and loops/);
    expect(backend.applySyncRestore).not.toHaveBeenCalled();
    await user.click(
      within(dialog).getByRole("button", { name: "Restore backup" }),
    );
    await waitFor(() =>
      expect(backend.applySyncRestore).toHaveBeenCalledWith(7, "a"),
    );
    expect(
      await screen.findByText("Rekordbox backup restored."),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("region", { name: "Restore preview" }),
    ).not.toBeInTheDocument();
  });

  it("shows the new preview when the files changed since", async () => {
    const { user, preview } = await openPreview();
    backend.planSyncRestore.mockResolvedValue({
      ...RESTORE,
      token: "b",
      lost: ["Tracks: 5 added"],
    });
    await user.click(within(preview).getByRole("button", { name: "Restore…" }));
    expect(await screen.findByText("Tracks: 5 added")).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(backend.applySyncRestore).not.toHaveBeenCalled();
  });

  it("says when it can't tell what would be lost", async () => {
    const { user, preview } = await openPreview({
      ...RESTORE,
      lost: [],
      lost_unknown: true,
    });
    expect(
      within(preview).getByText(/can't tell whether the files changed/),
    ).toBeInTheDocument();
    await user.click(within(preview).getByRole("button", { name: "Restore…" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent(
      /can't tell whether the files changed/,
    );
  });

  it("doesn't restore while the app is running", async () => {
    const { user, preview } = await openPreview({
      ...RESTORE,
      app_running: true,
    });
    expect(
      within(preview).getByText(/Rekordbox is running/),
    ).toBeInTheDocument();
    await user.click(within(preview).getByRole("button", { name: "Restore…" }));
    expect(
      await screen.findByText("Quit Rekordbox first, then restore."),
    ).toBeInTheDocument();
    expect(backend.applySyncRestore).not.toHaveBeenCalled();
  });

  it("offers nothing for a missing backup", async () => {
    backend.syncHistory.mockResolvedValue([RUN]);
    backend.syncBackups.mockResolvedValue([
      { run_id: 7, size_bytes: null, is_restore: false },
    ]);
    await openSync();
    const history = card("History");
    expect(await within(history).findByText("Missing")).toBeInTheDocument();
    expect(within(history).queryByRole("button")).not.toBeInTheDocument();
  });
});

describe("Interrupted syncs", () => {
  it("are finished at launch and reported", async () => {
    backend.recoverSyncs.mockResolvedValueOnce([
      { ...INTERRUPTED, state: "finished", message: "It's finished now." },
    ]);
    await renderApp();
    expect(await screen.findByText("It's finished now.")).toBeInTheDocument();
  });

  it("stay listed until they are settled or kept", async () => {
    backend.recoverSyncs.mockResolvedValue([INTERRUPTED]);
    const { user } = await openSync();
    const banner = (await screen.findByText(INTERRUPTED.message)).closest(
      "[role=alert]",
    ) as HTMLElement;
    const calls = backend.recoverSyncs.mock.calls.length;
    await user.click(within(banner).getByRole("button", { name: "Try again" }));
    await waitFor(() =>
      expect(backend.recoverSyncs.mock.calls.length).toBeGreaterThan(calls),
    );
    await user.click(
      within(banner).getByRole("button", { name: "Keep current files…" }),
    );
    backend.recoverSyncs.mockResolvedValue([]);
    await user.click(
      within(screen.getByRole("alertdialog")).getByRole("button", {
        name: "Keep current files",
      }),
    );
    await waitFor(() =>
      expect(backend.keepInterruptedSync).toHaveBeenCalledWith("1"),
    );
    await waitFor(() =>
      expect(screen.queryByText(INTERRUPTED.message)).not.toBeInTheDocument(),
    );
  });

  it("offer the backup when they left the database damaged", async () => {
    const damaged = {
      ...INTERRUPTED,
      state: "needs_decision",
      message: "The database is damaged.",
      run_id: 7,
      damaged: true,
    };
    backend.recoverSyncs.mockResolvedValue([damaged]);
    backend.planSyncRestore.mockResolvedValue(RESTORE);
    const { user } = await openSync();
    await user.click(
      await screen.findByRole("button", { name: "Keep current files…" }),
    );
    let dialog = screen.getByRole("alertdialog");
    expect(dialog).toHaveTextContent("this doesn't repair it");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(backend.keepInterruptedSync).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Restore backup…" }));
    dialog = screen.getByRole("alertdialog");
    expect(dialog).toHaveTextContent("You lose changes made in Rekordbox");
    backend.recoverSyncs.mockResolvedValue([]);
    await user.click(
      within(dialog).getByRole("button", { name: "Restore backup" }),
    );
    expect(
      await screen.findByText("Rekordbox backup restored."),
    ).toBeInTheDocument();
    expect(backend.keepInterruptedSync).toHaveBeenCalledWith(damaged.id);
    expect(backend.applySyncRestore).toHaveBeenCalledWith(7, RESTORE.token);
    await waitFor(() =>
      expect(screen.queryByText(damaged.message)).not.toBeInTheDocument(),
    );
  });

  it("stay listed while a sync is running", async () => {
    backend.recoverSyncs.mockResolvedValue([INTERRUPTED]);
    const { user } = await openSync();
    const message = await screen.findByText(INTERRUPTED.message);
    backend.recoverSyncs.mockRejectedValue({
      code: "sync_busy",
      message: "another Overtone is writing",
    });
    const calls = backend.recoverSyncs.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() =>
      expect(backend.recoverSyncs.mock.calls.length).toBeGreaterThan(calls),
    );
    await act(async () => {});
    expect(message).toBeInTheDocument();
    expect(
      screen.queryByText(/Couldn't check for interrupted syncs/),
    ).not.toBeInTheDocument();
  });

  it("show up as soon as a sync fails partway", async () => {
    const { user } = await openSync();
    const serato = card("Serato");
    await user.click(within(serato).getByRole("button", { name: "Preview" }));
    const apply = within(serato).getByRole("button", { name: "Apply" });
    await waitFor(() => expect(apply).toBeEnabled());
    backend.applySeratoSync.mockRejectedValue({
      code: "sync_interrupted",
      message: "Serato opened partway.",
    });
    backend.recoverSyncs.mockResolvedValue([INTERRUPTED]);
    backend.syncHistory.mockResolvedValue([{ ...RUN, status: "running" }]);
    await user.click(apply);
    await user.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", {
        name: "Apply to Serato",
      }),
    );
    expect(await screen.findByText(INTERRUPTED.message)).toBeInTheDocument();
    expect(await screen.findByText("Not finished")).toBeInTheDocument();
  });
});
