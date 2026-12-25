/** Every menu item that writes asks first, about what it was chosen for. */
import { act, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import {
  COMMENT_TAGS,
  REKORDBOX_TAGS,
  REKORDBOX_XML,
  SERATO,
  TRAKTOR,
} from "../store/syncPlans";
import { useToasts } from "../store/toasts";
import { dispatchSelection, showVibe, useUi } from "../store/ui";
import { settleConfirm, useConfirm } from "../store/confirm";
import { backend, resetBackend } from "../test/backendMock";
import { SERATO_PLAN } from "../test/fixtures";
import { renderApp, resetStores } from "../test/render";
import { canRun, runCommand } from "./commands";
import { MENU_COMMANDS } from "./spec";

vi.mock("../lib/backend", () => import("../test/backendMock"));
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(async () => null),
  save: vi.fn(async () => null),
}));

const mocks = backend as unknown as Record<
  string,
  Mock<(...args: unknown[]) => unknown>
>;

/** Everything in the backend that writes, moves, or deletes on disk. */
const WRITES = [
  "writeTags",
  "restoreOriginalTags",
  "repairTracks",
  "convertTracks",
  "discardConversion",
  "exportTracks",
  "exportForPlayers",
  "exportPlayHistory",
  "deleteVibe",
  "applyTagMirror",
  "restoreComments",
  "applySeratoSync",
  "exportRekordboxXml",
  "applyRekordboxTags",
  "applyTraktorSync",
  "applySyncRestore",
  "importCollection",
];

/** The items that write to files or the library, and what each one writes. */
const ITEMS: Record<string, { write: string; accept: string; says: string[] }> =
  {
    "track.writeTags": {
      write: "writeTags",
      accept: "Write",
      says: ["“Alpha” (1.flac)", "Title: Old → Alpha"],
    },
    "track.restoreTags": {
      write: "restoreOriginalTags",
      accept: "Restore",
      says: ["“Alpha” (1.flac)"],
    },
    "track.repair": {
      write: "repairTracks",
      accept: "Repair",
      says: ["“Alpha” (1.flac)", "1 (repaired).flac"],
    },
    "track.convert": {
      write: "convertTracks",
      accept: "Convert",
      says: ["“Alpha” (1.flac)", "1 (copy).flac"],
    },
    "track.discardCopy": {
      write: "discardConversion",
      accept: "Discard",
      says: ["“Alpha” (1.flac)", "1 (copy).flac"],
    },
    "library.writeTags": {
      write: "writeTags",
      accept: "Write",
      says: ["“Alpha” (1.flac)"],
    },
    "library.convert": {
      write: "convertTracks",
      accept: "Convert",
      says: ["1 track will get a FLAC"],
    },
    "vibe.delete": { write: "deleteVibe", accept: "Delete vibe", says: [] },
    "sync.restoreComments": {
      write: "restoreComments",
      accept: "Restore",
      says: [],
    },
  };

const PREVIEWS = {
  "sync.serato": SERATO,
  "sync.rekordbox": REKORDBOX_XML,
  "sync.rekordboxTags": REKORDBOX_TAGS,
  "sync.traktor": TRAKTOR,
  "sync.comments": COMMENT_TAGS,
} as const;

const path = "/music/1.flac";
/** Lets everything a chosen item waits for finish. */
const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 30));
  });
const run = async (id: string) => {
  act(() => runCommand(id));
  await settle();
};
const written = () => WRITES.filter((name) => mocks[name].mock.calls.length);

function plansWithChanges() {
  mocks.planTagWrites.mockResolvedValue([
    {
      track_id: 1,
      path,
      changes: [{ field: "title", before: "Old", after: "Alpha", note: null }],
    },
  ]);
  mocks.planRepair.mockResolvedValue({
    planned: [
      {
        track_id: 1,
        source: path,
        output: "/music/1 (repaired).flac",
        fixes: [],
        dropped: [],
      },
    ],
    repaired: [],
    skipped: [],
    failures: [],
    written: false,
  });
  mocks.planConversion.mockResolvedValue({
    planned: [
      {
        track_id: 1,
        source: path,
        output: "/music/1 (copy).flac",
        serato: [],
        dropped: [],
      },
    ],
    skipped: [],
  });
  mocks.planSeratoSync.mockResolvedValue([SERATO_PLAN]);
  mocks.planRekordboxExport.mockResolvedValue({
    path: "/music/rekordbox.xml",
    track_count: 1,
    playlist_count: 1,
    playlists: [],
    changed: true,
    exists: true,
  });
  mocks.planRekordboxTags.mockResolvedValue({
    db_path: "/pioneer/master.db",
    create_category: true,
    tags: [],
    added: 1,
    removed: 0,
    skipped_tracks: [],
    changed: true,
    rekordbox_running: false,
    agent_running: false,
  });
  mocks.planTraktorSync.mockResolvedValue({
    collection: "/traktor/collection.nml",
    traktor_version: "20",
    playlists: [],
    track_count: 1,
    skipped_tracks: [],
    changed: true,
    has_existing_folder: false,
  });
  mocks.planTagMirror.mockResolvedValue([
    { track_id: 1, path, before: null, after: "#dubs" },
  ]);
}

/** Track 1 in one vibe: a WAV with a copy, and values Overtone wrote. */
async function start() {
  const tracks = await backend.listTracks();
  mocks.listTracks.mockResolvedValue(
    tracks.map((track) =>
      track.id === 1
        ? { ...track, path, properties: { ...track.properties, format: "wav" } }
        : track,
    ),
  );
  plansWithChanges();
  return renderApp();
}

/** What the inspector would know, set for the item that needs it. */
async function detailsFor(id: string) {
  const details = await backend.trackDetails(1);
  mocks.trackDetails.mockResolvedValue({
    ...details,
    restorable: true,
    conversion:
      id === "track.convert" ? null : { output_path: "/music/1 (copy).flac" },
  });
}

function choose(id: string) {
  act(() => {
    showVibe(id.startsWith("vibe.") ? 1 : null);
    dispatchSelection("library", { type: "select", id: 1 });
  });
}

beforeEach(() => {
  resetBackend();
  resetStores();
});

describe("items that write", () => {
  it.each(Object.entries(ITEMS))(
    "%s waits for its dialog",
    async (id, { write, accept, says }) => {
      await detailsFor(id);
      const { user } = await start();
      choose(id);
      await run(id);
      let dialog = screen.getByRole("alertdialog");
      for (const text of says) expect(dialog).toHaveTextContent(text);
      expect(written()).toEqual([]);
      await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
      await settle();
      expect(written()).toEqual([]);

      choose(id);
      await run(id);
      dialog = screen.getByRole("alertdialog");
      expect(written()).toEqual([]);
      await user.click(within(dialog).getByRole("button", { name: accept }));
      await settle();
      expect(written()).toEqual([write]);
      expect(mocks[write]).toHaveBeenCalledOnce();
    },
  );

  // A new item that writes fails here until it asks, and then below until it's
  // in the list above.
  it("are the only ones that ask, and nothing writes unasked", async () => {
    const asked: string[] = [];
    for (const { id, url } of MENU_COMMANDS) {
      if (url) continue;
      resetBackend();
      resetStores();
      await detailsFor(id);
      const { unmount } = await start();
      choose(id);
      const could = canRun(id);
      await run(id);
      expect(written(), id).toEqual([]);
      if (useConfirm.getState().request) {
        asked.push(id);
        act(() => settleConfirm(false));
      }
      if (ITEMS[id]) expect(could, id).toBe(true);
      unmount();
    }
    expect(asked.sort()).toEqual(Object.keys(ITEMS).sort());
  }, 120_000);

  it("name their track when the selection has moved on", async () => {
    for (const [id, plan] of [
      ["track.writeTags", "planTagWrites"],
      ["track.repair", "planRepair"],
      ["track.convert", "planConversion"],
      ["track.restoreTags", "trackDetails"],
      ["track.discardCopy", "trackDetails"],
    ]) {
      resetBackend();
      resetStores();
      await detailsFor(id);
      const { user, unmount } = await start();
      act(() => useUi.setState({ inspectorOpen: false }));
      const ready: unknown = await mocks[plan](1);
      let arrive!: () => void;
      mocks[plan].mockReturnValueOnce(
        new Promise((resolve) => (arrive = () => resolve(ready))),
      );
      choose(id);
      act(() => runCommand(id));
      act(() => dispatchSelection("library", { type: "select", id: 2 }));
      expect(screen.queryByRole("alertdialog"), id).toBeNull();
      arrive();
      const dialog = await screen.findByRole("alertdialog");
      expect(dialog, id).toHaveTextContent("“Alpha” (1.flac)");
      await user.click(
        within(dialog).getByRole("button", { name: ITEMS[id].accept }),
      );
      await settle();
      const [target] = mocks[ITEMS[id].write].mock.calls[0];
      expect([target].flat(), id).toEqual([1]);
      unmount();
    }
  });

  it("say so when there is nothing to do", async () => {
    await start();
    choose("track.discardCopy");
    await run("track.discardCopy");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(useToasts.getState().toasts.at(-1)?.message).toBe(
      "“Alpha” (1.flac) has no copy to discard.",
    );
    expect(canRun("track.discardCopy")).toBe(false);
  });
});

describe("sync previews", () => {
  it.each(Object.entries(PREVIEWS))(
    "%s shows the changes and stops there",
    async (id, target) => {
      await start();
      await run(id);
      await waitFor(() =>
        expect(target.use.getState()).toMatchObject({ busy: null }),
      );
      await settle();
      expect(target.use.getState().plan).not.toBeNull();
      expect(useUi.getState().view).toBe("sync");
      expect(screen.queryByRole("alertdialog")).toBeNull();
      expect(useUi.getState().modal).toBeNull();
      expect(written()).toEqual([]);
    },
  );
});
