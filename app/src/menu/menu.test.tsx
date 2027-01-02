// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CollectionTree } from "../components/CollectionTree";
import { open } from "../lib/fileDialog";
import { SHORTCUT_GROUPS } from "../lib/shortcuts";
import { selectedTrackIds } from "../store/actions";
import { useApple } from "../store/apple";
import { EXPORT_FORMATS } from "../store/jobRunners";
import { useJobs } from "../store/jobs";
import { useHistory } from "../store/history";
import { useLibrary } from "../store/library";
import { usePlayer } from "../store/player";
import { useQuickDouble } from "../store/quickDouble";
import { useSyncRecovery } from "../store/syncRecovery";
import { THEMES } from "../store/theme";
import { notify } from "../store/toasts";
import {
  clearFilters,
  closeModal,
  dispatchSelection,
  openModal,
  openTrackInspect,
  setView,
  showVibe,
  useUi,
} from "../store/ui";
import { stopNewVibe, useVibeEditor } from "../store/vibeEditor";
import { VISUALIZER_ORDER } from "../store/visualizer";
import { backend, resetBackend } from "../test/backendMock";
import { emptyHistory } from "../test/playHistory";
import { renderApp, resetStores } from "../test/render";
import { canRun, COMMAND_IDS, menuItems, runCommand } from "./commands";
import {
  hotkeyOf,
  MENU_COMMANDS,
  MENUS,
  shortcutLabel,
  type MenuCommand,
  type MenuEntry,
} from "./spec";

vi.mock("../lib/backend", () => import("../test/backendMock"));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: vi.fn() }));

const docs: string = readFileSync("../docs/desktop-app.md", "utf8");

const tauri = vi.hoisted(() => ({
  isTauri: vi.fn(() => false),
  choose: undefined as ((id: string) => void) | undefined,
}));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<object>()),
  isTauri: tauri.isTauri,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(
    async (name: string, handler: (event: { payload: string }) => void) => {
      if (name !== "menu-command") return () => {};
      tauri.choose = (id) => handler({ payload: id });
      return () => {
        tauri.choose = undefined;
      };
    },
  ),
}));

const plugin = await import("@tauri-apps/plugin-dialog");

beforeEach(() => {
  resetBackend();
  resetStores();
  tauri.isTauri.mockReturnValue(false);
  tauri.choose = undefined;
  vi.mocked(plugin.open).mockReset().mockResolvedValue(null);
  vi.mocked(plugin.save).mockReset().mockResolvedValue(null);
});

afterEach(() => {
  vi.restoreAllMocks();
});

/** Leaves every preview running, so none has anything to show. */
function holdPreviews() {
  for (const plan of [
    backend.planSeratoSync,
    backend.planRekordboxExport,
    backend.planRekordboxTags,
    backend.planTraktorSync,
    backend.planTagMirror,
  ]) {
    plan.mockReturnValue(new Promise(() => {}));
  }
}

/**
 * Presses a menu item's shortcut, and tells whether the page took it. For the
 * + key that is what a US keyboard types with Shift and =.
 */
function press(key: string, modifier: "metaKey" | "ctrlKey"): boolean {
  const last = key.replace("Plus", "+").slice(-1);
  const names: Record<string, string> = {
    ",": "Comma",
    "=": "Equal",
    "+": "Equal",
    "-": "Minus",
  };
  const code = names[last] ?? (/\d/.test(last) ? `Digit${last}` : `Key${last}`);
  const target = document.activeElement ?? document.body;
  const init = {
    key: last.toLowerCase(),
    code,
    shiftKey: last === "+",
    [modifier]: true,
  };
  const taken = !fireEvent.keyDown(target, init);
  fireEvent.keyUp(target, init);
  return taken;
}

const run = (id: string) => act(() => runCommand(id));
const item = (id: string) => menuItems()[id];
const select = (id: number) =>
  act(() => dispatchSelection("library", { type: "select", id }));

function submenu(title: string): MenuCommand[] {
  const find = (entries: readonly MenuEntry[]): MenuEntry[] | undefined => {
    for (const entry of entries) {
      if (!("items" in entry)) continue;
      const found = entry.title === title ? entry.items : find(entry.items);
      if (found) return found;
    }
    return undefined;
  };
  return (find(MENUS) ?? []).filter((e): e is MenuCommand => "id" in e);
}

describe("the menu's contents", () => {
  it("has something to run for every item, and an item for every command", () => {
    const ids = MENU_COMMANDS.filter(({ url }) => !url).map(({ id }) => id);
    expect([...ids].sort()).toEqual([...COMMAND_IDS].sort());
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("checks only the items that are drawn with a checkmark", async () => {
    await renderApp();
    for (const { id, check, url } of MENU_COMMANDS) {
      if (url) continue;
      expect(item(id).checked !== undefined, id).toBe(check ?? false);
    }
  });

  it("gives every shortcut to one item, always with Command", () => {
    const keys = MENU_COMMANDS.flatMap(({ key }) => (key ? [key] : []));
    expect(new Set(keys).size).toBe(keys.length);
    // A shortcut without Command would take that key from text fields.
    for (const key of keys) {
      expect(key).toMatch(/^Cmd\+(Shift\+)?([A-Z0-9,-]|Plus)$/);
    }
    // The page keeps these for itself, beside the text fields' own.
    for (const taken of ["Cmd+Z", "Cmd+A", "Cmd+4"]) {
      expect(keys).not.toContain(taken);
    }
  });

  it("lists every shortcut in the app's help and in the docs", () => {
    const help = SHORTCUT_GROUPS.flatMap((g) => g.shortcuts).flatMap(
      ({ keys }) => keys,
    );
    for (const { id, key } of MENU_COMMANDS) {
      if (!key) continue;
      expect(help, id).toContain(shortcutLabel(key));
      expect(docs, id).toContain(`\`${shortcutLabel(key)}\``);
    }
    const menu = MENU_COMMANDS.map(({ key }) => key && shortcutLabel(key));
    const own = ["⌘ A", "⌘ Z", "⌘ 4"];
    for (const keys of help.filter((k) => k.startsWith("⌘"))) {
      expect([...menu, ...own]).toContain(keys);
    }
  });

  it("offers the same choices as the app", () => {
    expect(submenu("Export a Copy").map(({ title }) => title)).toEqual(
      EXPORT_FORMATS.map(({ label }) => `${label}…`),
    );
    expect(submenu("Theme").map(({ id }) => id)).toEqual(
      THEMES.map((theme) => `theme.${theme}`),
    );
    expect(
      submenu("Visualizer Options")
        .slice(0, VISUALIZER_ORDER.length)
        .map(({ id }) => id),
    ).toEqual(VISUALIZER_ORDER.map((scene) => `visualizer.${scene}`));
  });

  it("writes a shortcut the way each reader needs it", () => {
    expect(shortcutLabel("Cmd+Shift+K")).toBe("⌘ Shift K");
    expect(hotkeyOf("Cmd+Shift+K")).toBe("mod+shift+k");
    expect(hotkeyOf("Cmd+,")).toBe("mod+comma");
    expect(shortcutLabel("Cmd+Plus")).toBe("⌘ +");
  });
});

describe("available and checked items", () => {
  it("follows the view", async () => {
    await renderApp();
    expect(item("view.library").checked).toBe(true);
    expect(item("view.sync").checked).toBe(false);
    expect(item("sort.artist")).toEqual({ enabled: true, checked: true });
    run("view.sync");
    expect(useUi.getState().view).toBe("sync");
    expect(item("view.library").checked).toBe(false);
    expect(item("view.sync").checked).toBe(true);
    expect(item("sort.artist").enabled).toBe(false);
    expect(item("filter.missing").enabled).toBe(false);
  });

  it("needs a selection for the Track menu", async () => {
    await renderApp();
    const ids = ["track.play", "track.queue", "export.cdj"];
    for (const id of ids) expect(canRun(id), id).toBe(false);
    select(1);
    for (const id of ids) expect(canRun(id), id).toBe(true);
    act(() => dispatchSelection("library", { type: "toggle", id: 2 }));
    expect(canRun("track.play")).toBe(false);
    expect(canRun("export.cdj")).toBe(false);
    expect(canRun("track.queue")).toBe(true);
    expect(canRun("track.double")).toBe(true);
  });

  it("can't touch a missing file, or any file during a job", async () => {
    await renderApp();
    select(1);
    const files = [
      "track.writeTags",
      "track.repair",
      "track.restoreTags",
      "track.integrity",
      "export.flac",
    ];
    for (const id of files) expect(canRun(id), id).toBe(true);
    act(() =>
      useJobs.setState((s) => ({
        background: { ...s.background, running: true, kind: "lookup" },
      })),
    );
    for (const id of [...files, "library.writeTags", "library.audit"]) {
      expect(canRun(id), id).toBe(false);
    }
    expect(canRun("library.cancel")).toBe(true);
    act(() =>
      useJobs.setState((s) => ({
        background: { ...s.background, running: false },
      })),
    );
    expect(canRun("library.cancel")).toBe(false);
    act(() =>
      useLibrary.setState((s) => {
        const track = s.tracks.get(1);
        if (!track) return s;
        return {
          tracks: new Map(s.tracks).set(1, { ...track, missing_since: 1 }),
        };
      }),
    );
    for (const id of [...files, "track.play"]) {
      expect(canRun(id), id).toBe(false);
    }
  });

  it("acts on the vibe chosen in the sidebar", async () => {
    await renderApp();
    expect(canRun("vibe.rename")).toBe(false);
    const vibe = useLibrary.getState().vibes[0];
    act(() => showVibe(vibe.id));
    expect(item("view.library").checked).toBe(false);
    expect(canRun("filter.directOnly")).toBe(true);
    run("vibe.rename");
    expect(useVibeEditor.getState().renaming).toBe(vibe.id);
    expect(screen.getByDisplayValue(vibe.path)).toBeInTheDocument();
    act(() => setView("sync"));
    expect(canRun("vibe.delete")).toBe(false);
  });

  it("names Play and the steps after what is playing", async () => {
    await renderApp();
    expect(item("playback.toggle")).toEqual({ enabled: true });
    act(() =>
      usePlayer.setState({ playing: true, source: { kind: "track", id: 1 } }),
    );
    expect(item("playback.toggle").title).toBe("Pause");
    expect(canRun("playback.forward")).toBe(true);
    act(() => setView("double"));
    // Quick Double has its own transport, and nothing is loaded in it.
    expect(item("playback.toggle")).toEqual({ enabled: false });
    expect(item("playback.next").title).toBe("Next Deck B Candidate");
    expect(canRun("double.swap")).toBe(false);
  });

  it("offers the inspector's own controls only while it shows", async () => {
    await renderApp();
    expect(canRun("spectrogram.zoomIn")).toBe(false);
    act(() => openTrackInspect(1, "library"));
    expect(canRun("spectrogram.zoomIn")).toBe(true);
    expect(canRun("spectrogram.zoomOut")).toBe(false);
    run("spectrogram.zoomIn");
    expect(canRun("spectrogram.zoomOut")).toBe(true);
    run("spectrogram.log");
    expect(item("spectrogram.log").checked).toBe(true);
    expect(screen.getByRole("button", { name: "Log" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    act(() => setView("library"));
    expect(canRun("spectrogram.zoomIn")).toBe(false);
    expect(item("spectrogram.log").checked).toBe(false);
  });

  it("offers Undo while a message does", async () => {
    await renderApp();
    expect(canRun("edit.undoLatest")).toBe(false);
    const undo = vi.fn();
    act(() => void notify("Tagged", { label: "Undo", onSelect: undo }));
    run("edit.undoLatest");
    expect(undo).toHaveBeenCalledOnce();
    expect(canRun("edit.undoLatest")).toBe(false);
  });

  it("finishes an interrupted sync only when there is one", async () => {
    await renderApp();
    expect(canRun("sync.recover")).toBe(false);
    act(() =>
      useSyncRecovery.setState({ interrupted: [{ run_id: 1 } as never] }),
    );
    backend.recoverSyncs.mockClear();
    run("sync.recover");
    await waitFor(() => expect(backend.recoverSyncs).toHaveBeenCalledOnce());
  });
});

describe("dialogs", () => {
  it("leaves nothing to run while one is open", async () => {
    await renderApp();
    select(1);
    act(() => openModal("shortcuts"));
    for (const [id, { enabled }] of Object.entries(menuItems())) {
      expect(enabled, id).toBe(false);
    }
    run("view.sync");
    expect(useUi.getState().view).toBe("library");
    act(closeModal);
    expect(canRun("view.sync")).toBe(true);
  });

  it("counts the Import Collection tree when it fills the window", async () => {
    // jsdom has no modal dialogs.
    const { prototype } = HTMLDialogElement;
    const before = { show: prototype.showModal, close: prototype.close };
    const shown = vi.fn();
    const closed = vi.fn();
    Object.assign(prototype, { showModal: shown, close: closed });
    const matches = vi.spyOn(prototype, "matches").mockReturnValue(true);
    try {
      act(() => setView("collection"));
      const { unmount } = render(
        <CollectionTree
          nodes={[]}
          item="folder"
          selected={undefined}
          select={vi.fn()}
          editor={null}
        />,
      );
      const fill = () =>
        fireEvent.click(screen.getByRole("button", { name: "Full screen" }));
      fill();
      expect(shown).toHaveBeenCalledOnce();
      expect(canRun("view.sync")).toBe(false);
      expect(canRun("library.scan")).toBe(false);
      closed.mockClear();

      // The page can still leave by its own keys. An open modal that is hidden
      // would block the next view.
      act(() => setView("settings"));
      expect(closed).toHaveBeenCalledOnce();
      expect(canRun("view.sync")).toBe(true);
      act(() => setView("collection"));
      screen.getByRole("button", { name: "Full screen" });

      // A question from a job that just ended has to be on top.
      fill();
      closed.mockClear();
      act(() => openModal("confirm"));
      expect(closed).toHaveBeenCalledOnce();
      act(closeModal);

      fill();
      expect(canRun("view.sync")).toBe(false);
      unmount();
      expect(canRun("view.sync")).toBe(true);
    } finally {
      matches.mockRestore();
      Object.assign(prototype, {
        showModal: before.show,
        close: before.close,
      });
    }
  });

  it("waits for a system file dialog", async () => {
    await renderApp();
    let close!: (path: null) => void;
    vi.mocked(plugin.open).mockReturnValueOnce(
      new Promise((resolve) => (close = resolve)),
    );
    let picked!: Promise<unknown>;
    act(() => {
      picked = open();
    });
    expect(canRun("library.scan")).toBe(false);
    await act(async () => {
      close(null);
      await picked;
    });
    expect(canRun("library.scan")).toBe(true);
  });
});

describe("running items", () => {
  it("does what the control in the app does", async () => {
    await renderApp();
    run("edit.selectTracks");
    expect(selectedTrackIds().length).toBeGreaterThan(2);
    run("edit.deselectTracks");
    expect(selectedTrackIds()).toEqual([]);

    run("edit.find");
    expect(document.activeElement).toBe(
      screen.getByRole("searchbox", { name: /^Search title/ }),
    );
    run("filter.missing");
    expect(screen.getByRole("button", { name: "Missing" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    run("filter.clear");
    expect(useUi.getState().tables.library.missing).toBe("any");

    run("sort.bpm");
    run("sort.desc");
    expect(useUi.getState().tables.library.sort).toEqual({
      key: "bpm",
      dir: "desc",
    });

    run("vibe.new");
    expect(useVibeEditor.getState().creating).toBe("");
    run("view.queue");
    expect(
      screen.getByRole("complementary", { name: "Queue" }),
    ).toBeInTheDocument();
    run("help.shortcuts");
    expect(useUi.getState().modal).toBe("shortcuts");
  });

  it("keeps a new vibe's name when New Vibe is chosen again", async () => {
    const { user } = await renderApp();
    act(() => showVibe(1));
    run("vibe.nest");
    const name = screen.getByRole("textbox", { name: "New vibe name" });
    await user.type(name, "Half");
    run("vibe.new");
    expect(screen.getByRole("textbox", { name: "New vibe name" })).toHaveValue(
      "Dubs/Half",
    );
  });

  it("opens the Vibes page, not the list opened last", async () => {
    await renderApp();
    run("view.library");
    run("view.sync");
    run("view.vibes");
    expect(useUi.getState().view).toBe("vibes");
    expect(item("view.vibes").checked).toBe(true);
  });

  it("exports the play history from the page's own table choice", async () => {
    backend.playHistoryReport.mockImplementation(async (query) => {
      const report = emptyHistory(query);
      return { ...report, record: { ...report.record, entries: 3 } };
    });
    await renderApp();
    vi.mocked(plugin.save).mockResolvedValue("/tmp/history");
    run("file.exportHistoryCsv");
    await waitFor(() =>
      expect(backend.exportPlayHistory).toHaveBeenLastCalledWith(
        expect.anything(),
        "plays",
        "/tmp/history",
      ),
    );
    const table = await screen.findByRole("combobox", {
      name: "Table to export",
    });
    fireEvent.change(table, { target: { value: "artists" } });
    run("file.exportHistoryCsv");
    await waitFor(() =>
      expect(backend.exportPlayHistory).toHaveBeenLastCalledWith(
        expect.anything(),
        "artists",
        "/tmp/history",
      ),
    );
    run("file.exportHistoryJson");
    await waitFor(() =>
      expect(backend.exportPlayHistory).toHaveBeenLastCalledWith(
        expect.anything(),
        null,
        "/tmp/history",
      ),
    );
  });

  it("has no play history to export before there is one", async () => {
    await renderApp();
    // On a busy machine the background load can be done by now.
    act(() => useHistory.setState({ report: null }));
    run("file.exportHistoryJson");
    expect(
      await screen.findByText("There's no play history to export yet."),
    ).toBeInTheDocument();
    expect(plugin.save).not.toHaveBeenCalled();
    expect(canRun("file.exportHistoryJson")).toBe(false);
  });

  it("says when mapping may download models, as Settings does", async () => {
    await renderApp();
    await waitFor(() => expect(canRun("library.map")).toBe(true));
    expect(item("library.map").title).toBe(
      "Map New Tracks (May Download About 158 MB)",
    );
    act(() =>
      useApple.setState({
        features: {
          music_understanding: { state: "ready", message: null },
          foundation_models: { state: "ready", message: null },
        },
      }),
    );
    expect(item("library.map").title).toBeUndefined();
  });

  it("opens Sync at sections that exist", async () => {
    holdPreviews();
    await renderApp();
    const shown: string[] = [];
    vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(function (
      this: Element,
    ) {
      shown.push(this.getAttribute("aria-labelledby") ?? "");
    });
    const sections: Record<string, string> = {
      "sync.serato": "sync-serato",
      "sync.rekordbox": "sync-rekordbox",
      "sync.rekordboxTags": "sync-rekordbox-my-tags",
      "sync.traktor": "sync-traktor",
      "sync.comments": "sync-comment-tags",
      "sync.usb": "sync-usb-stick",
      "sync.restore": "sync-history",
    };
    for (const [id, heading] of Object.entries(sections)) {
      await waitFor(() => expect(canRun(id)).toBe(true));
      run(id);
      await waitFor(() => expect(shown).toContain(heading));
    }
  });
});

describe("who runs a shortcut", () => {
  const onMac = () =>
    vi
      .spyOn(navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");

  it("is the page where there is no menu bar", async () => {
    await renderApp();
    expect(press("Cmd+2", "ctrlKey")).toBe(true);
    expect(useUi.getState().view).toBe("review");
    expect(press("Cmd+,", "ctrlKey")).toBe(true);
    expect(useUi.getState().view).toBe("settings");
    expect(press("Cmd+N", "ctrlKey")).toBe(true);
    expect(useVibeEditor.getState().creating).toBe("");
    act(stopNewVibe);
    // Nothing to zoom here, so the browser keeps its own shortcut.
    expect(press("Cmd+=", "ctrlKey")).toBe(false);
    act(() => openTrackInspect(1, "library"));
    expect(press("Cmd+-", "ctrlKey")).toBe(false);
    for (const [key, code, shiftKey] of [
      ["=", "Equal", false],
      ["+", "Equal", true],
      ["+", "NumpadAdd", false],
      // Where a German keyboard has it.
      ["+", "BracketRight", false],
    ] as const) {
      const zoom = { key, code, shiftKey, ctrlKey: true };
      expect(fireEvent.keyDown(document.body, zoom), code).toBe(false);
      fireEvent.keyUp(document.body, zoom);
      expect(press("Cmd+-", "ctrlKey"), code).toBe(true);
      // One step out undoes it, so it zoomed in once.
      expect(canRun("spectrogram.zoomOut"), code).toBe(false);
    }
  });

  it("leaves a Mac browser its own shortcuts", async () => {
    onMac();
    await renderApp();
    act(() => usePlayer.setState({ source: { kind: "track", id: 1 } }));
    expect(canRun("playback.inspect")).toBe(true);
    expect(press("Cmd+L", "metaKey")).toBe(false);
    expect(press("Cmd+O", "metaKey")).toBe(false);
    expect(useUi.getState().view).toBe("library");
    expect(plugin.open).not.toHaveBeenCalled();
    expect(press("Cmd+3", "metaKey")).toBe(true);
    expect(useUi.getState().view).toBe("sync");
  });

  it("splits the zoom keys between the page and the Mac menu", async () => {
    onMac();
    tauri.isTauri.mockReturnValue(true);
    await renderApp();
    act(() => openTrackInspect(1, "library"));
    // The menu's own key.
    expect(press("Cmd+Plus", "metaKey")).toBe(false);
    expect(canRun("spectrogram.zoomOut")).toBe(false);
    // The menu doesn't answer to this one.
    expect(press("Cmd+=", "metaKey")).toBe(true);
    expect(canRun("spectrogram.zoomOut")).toBe(true);
    expect(press("Cmd+-", "metaKey")).toBe(false);
    run("spectrogram.zoomOut");
    expect(canRun("spectrogram.zoomOut")).toBe(false);
  });

  it("is the menu alone in the Mac app, except for the page's own", async () => {
    onMac();
    tauri.isTauri.mockReturnValue(true);
    await renderApp();
    select(1);
    for (const { id, key } of MENU_COMMANDS) {
      // Left alone, the key goes on to the menu bar.
      if (key) expect(press(key, "metaKey"), id).toBe(false);
    }
    expect(useUi.getState().modal).toBeNull();
    expect(useUi.getState().view).toBe("library");
    expect(useVibeEditor.getState().creating).toBeNull();

    // Undo belongs to the app until you type, then to the field.
    const undo = vi.fn();
    act(() => void notify("Tagged", { label: "Undo", onSelect: undo }));
    screen.getByRole("searchbox", { name: /^Search title/ }).focus();
    expect(press("Cmd+Z", "metaKey")).toBe(false);
    expect(undo).not.toHaveBeenCalled();
    (document.activeElement as HTMLElement).blur();
    expect(press("Cmd+Z", "metaKey")).toBe(true);
    expect(undo).toHaveBeenCalledOnce();
  });

  it("keeps plain keys for typing and listening", async () => {
    onMac();
    tauri.isTauri.mockReturnValue(true);
    const { user } = await renderApp();
    await user.click(screen.getByRole("searchbox", { name: /^Search title/ }));
    await user.keyboard("q 1");
    expect(useUi.getState().tables.library.query).toBe("q 1");
    act(() => clearFilters("library"));
    (document.activeElement as HTMLElement).blur();
    await user.keyboard(" ");
    await waitFor(() => expect(backend.playerLoad).toHaveBeenCalled());
  });
});

describe("the connection to the menu bar", () => {
  const reports = () => backend.menuState.mock.calls.map(([items]) => items);
  const settle = () => new Promise((resolve) => setTimeout(resolve, 80));

  beforeEach(() => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    );
    tauri.isTauri.mockReturnValue(true);
  });

  it("isn't made without a menu bar", async () => {
    tauri.isTauri.mockReturnValue(false);
    await renderApp();
    await act(settle);
    expect(reports()).toEqual([]);
    expect(tauri.choose).toBeUndefined();
  });

  it("reports once the app is ready, then only what changes", async () => {
    await renderApp();
    // The play history loads last, in the background, and turns off its export.
    await waitFor(
      () =>
        expect(reports().at(-1)?.["file.exportHistoryCsv"]).toEqual({
          enabled: false,
        }),
      { timeout: 10_000 },
    );
    await act(settle);
    expect(reports().at(-1)?.["view.library"]).toEqual({
      enabled: true,
      checked: true,
    });

    const before = reports().length;
    act(() => {
      // The clock of a playing track, and a change no item depends on.
      for (let i = 1; i <= 20; i++) usePlayer.setState({ position: i });
      useQuickDouble.setState({ position: 4 });
      useUi.setState({ playerExpanded: true });
    });
    await act(settle);
    expect(reports().length).toBe(before);

    // Holding an arrow key moves the selection many times in a row.
    act(() => {
      for (const id of [3, 2, 1])
        dispatchSelection("library", { type: "select", id });
    });
    await waitFor(() => expect(reports().length).toBeGreaterThan(before));
    await act(settle);
    expect(reports().length).toBeLessThanOrEqual(before + 2);
    expect(reports().at(-1)?.["track.play"].enabled).toBe(true);
  });

  it("never lets an older report arrive last", async () => {
    let arrive!: () => void;
    backend.menuState.mockImplementationOnce(
      () => new Promise<void>((resolve) => (arrive = resolve)),
    );
    await renderApp();
    await waitFor(() => expect(reports()).toHaveLength(1));
    act(() => setView("sync"));
    await act(settle);
    expect(reports()).toHaveLength(1);
    arrive();
    await waitFor(() =>
      expect(reports().at(-1)?.["view.sync"].checked).toBe(true),
    );
  });

  it("ends with everything off, even if a report was on its way", async () => {
    let arrive!: () => void;
    backend.menuState.mockImplementationOnce(
      () => new Promise<void>((resolve) => (arrive = resolve)),
    );
    const { unmount } = await renderApp();
    await waitFor(() => expect(reports()).toHaveLength(1));
    unmount();
    await settle();
    expect(reports()).toHaveLength(1);
    arrive();
    await waitFor(() => expect(reports().at(-1)).toEqual({}));
    await settle();
    expect(reports()).toHaveLength(2);
  });

  it("runs a chosen item, unless it no longer applies", async () => {
    await renderApp();
    await waitFor(() => expect(tauri.choose).toBeDefined());
    act(() => tauri.choose?.("track.play"));
    expect(backend.playerLoad).not.toHaveBeenCalled();
    act(() => tauri.choose?.("track.tag"));
    expect(useUi.getState().modal).toBeNull();
    expect(
      screen.getByText("Select one or more tracks to tag them."),
    ).toBeInTheDocument();
    act(() => tauri.choose?.("view.sync"));
    expect(useUi.getState().view).toBe("sync");
  });

  it("turns everything off when the page goes away", async () => {
    const { unmount } = await renderApp();
    await waitFor(() => expect(reports().length).toBeGreaterThan(0));
    unmount();
    await waitFor(() => expect(reports().at(-1)).toEqual({}));
    expect(tauri.choose).toBeUndefined();
  });
});
