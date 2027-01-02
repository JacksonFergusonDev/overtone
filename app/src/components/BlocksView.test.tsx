import { act, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  selectBlock,
  addToBlock,
  annotatePair,
  newBlock,
  openTransition,
  saveDouble,
  useBlocks,
} from "../store/blocks";
import { setEnergy } from "../store/energy";
import {
  hasUnsavedChanges,
  loadDoublePair,
  useQuickDouble,
  patchTransition,
  setDoublePostDropBars,
} from "../store/quickDouble";
import { addToSetPlan, newSetPlan } from "../store/setPlans";
import { undoLatest } from "../store/toasts";
import { setView, useUi } from "../store/ui";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

const order = () =>
  useBlocks.getState().blocks[0].tracks.map(({ track_id }) => track_id);

/** Opens the app on a block of these tracks. */
async function openWith(...tracks: number[]) {
  const app = await renderApp();
  await act(() => newBlock(tracks));
  return app;
}

/** Saves the transition from Alpha into Bravo that Quick Double opens with. */
async function saveAlphaIntoBravo(user: {
  click: (element: Element) => Promise<void>;
}) {
  await act(async () => {
    setView("double");
    await loadDoublePair(1, 2, { autoplay: false });
  });
  await user.click(screen.getByRole("button", { name: "Save transition" }));
  await waitFor(() => expect(useBlocks.getState().transitions).toHaveLength(1));
}

describe("BlocksView", () => {
  it("makes a block, names it and adds tracks to it", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Blocks" }));
    await user.click(screen.getByRole("button", { name: "New block" }));
    const name = await screen.findByRole("textbox", { name: "Block name" });
    expect(name).toHaveFocus();
    await user.keyboard("Peak time{Enter}");
    expect(
      await screen.findByRole("button", { name: /Peak time 0 tracks/ }),
    ).toBeInTheDocument();

    await user.type(
      screen.getByRole("searchbox", { name: "Find a track to add" }),
      "brav",
    );
    await user.click(screen.getByRole("button", { name: "Add Bravo" }));
    await waitFor(() => expect(order()).toEqual([2]));
  });

  it("keeps a refused name in its field and says why", async () => {
    const { user } = await openWith(1);
    const name = screen.getByRole("textbox", { name: "Block name" });
    await user.clear(name);
    await user.type(name, "a/b{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("can't contain");
    expect(name).toHaveValue("a/b");
    expect(useBlocks.getState().blocks[0].name).toBe("Block 1");
  });

  it("reorders and removes tracks, and undoes a removal", async () => {
    const { user } = await openWith(1, 2, 3);
    await user.click(screen.getByRole("button", { name: "Move Bravo up" }));
    expect(order()).toEqual([2, 1, 3]);
    await user.click(screen.getByRole("button", { name: "Remove Alpha" }));
    expect(order()).toEqual([2, 3]);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    expect(order()).toEqual([2, 1, 3]);
    await waitFor(() =>
      expect(backend.setBlockTracks).toHaveBeenCalledTimes(3),
    );
    expect(await backend.listBlocks()).toMatchObject([
      { tracks: [{ track_id: 2 }, { track_id: 1 }, { track_id: 3 }] },
    ]);
  });

  it("shows the saved order again when a change fails", async () => {
    const { user } = await openWith(1, 2);
    backend.setBlockTracks.mockRejectedValueOnce({
      code: "database",
      message: "disk full",
    });
    await user.click(screen.getByRole("button", { name: "Move Bravo up" }));
    expect(await screen.findByText(/disk full/)).toBeInTheDocument();
    await waitFor(() => expect(order()).toEqual([1, 2]));
  });

  it("keeps quick edits that are made while another is being saved", async () => {
    await openWith(1);
    const { id } = useBlocks.getState().blocks[0];
    await act(() =>
      Promise.all([addToBlock(id, [2]), addToBlock(id, [3])]).then(() => {}),
    );
    expect(order()).toEqual([1, 2, 3]);
    expect((await backend.listBlocks())[0].tracks).toHaveLength(3);
  });

  it("says that a repeated track is exported once", async () => {
    await openWith(1, 2, 1);
    expect(
      screen.getAllByText(/Exported once, at its first place/),
    ).toHaveLength(1);
  });

  it("shows a transition saved in Quick Double and opens it as saved", async () => {
    const { user } = await openWith(1, 2);
    await saveAlphaIntoBravo(user);
    expect(
      screen.getByRole("button", { name: "Update transition" }),
    ).toBeInTheDocument();

    act(() => setView("blocks"));
    const join = screen.getByRole("group", { name: "Mix Alpha into Bravo" });
    expect(
      within(join).getByRole("combobox", { name: /^Kind of transition/ }),
    ).toHaveValue("double_drop");
    await user.click(within(join).getByRole("button", { name: "Practiced" }));
    await user.type(
      within(join).getByRole("textbox", { name: "Notes on Alpha into Bravo" }),
      "Swap bass on the 1",
    );
    await user.tab();
    await waitFor(() =>
      expect(useBlocks.getState().transitions[0]).toMatchObject({
        notes: "Swap bass on the 1",
        practiced: true,
      }),
    );

    const settings = useBlocks.getState().transitions[0].settings!;
    backend.doublePrepare.mockClear();
    await user.click(
      within(join).getByRole("button", { name: "Edit transition" }),
    );
    await waitFor(() => expect(backend.doublePrepare).toHaveBeenCalledTimes(1));
    expect(backend.doublePrepare.mock.calls[0][0]).toMatchObject({
      track_a: 1,
      track_b: 2,
      anchor_a_id: settings.point_a.anchor_id,
      anchor_b_id: settings.point_b.anchor_id,
      autoplay: false,
    });
    expect(useUi.getState().view).toBe("double");
  });

  it("says so when a saved drop is no longer there", async () => {
    const { user } = await openWith(1, 2);
    await saveAlphaIntoBravo(user);
    const settings = useBlocks.getState().transitions[0].settings!;
    act(() =>
      useBlocks.setState(({ transitions }) => ({
        transitions: transitions.map((saved) => ({
          ...saved,
          settings: {
            ...settings,
            point_a: { ...settings.point_a, position_sec: 999 },
          },
        })),
      })),
    );
    act(() => setView("blocks"));
    await user.click(
      screen.getByRole("button", {
        name: "Edit transition",
        description: /as you saved it/,
      }),
    );
    expect(
      await screen.findByText(/isn't where it was when you saved/),
    ).toBeInTheDocument();
  });

  it("takes notes and Practiced before anything is saved in Quick Double", async () => {
    const { user } = await openWith(1, 2);
    const join = screen.getByRole("group", { name: "Mix Alpha into Bravo" });
    await user.type(
      within(join).getByRole("textbox", { name: "Notes on Alpha into Bravo" }),
      "Long blend",
    );
    await user.click(within(join).getByRole("button", { name: "Practiced" }));
    await waitFor(() =>
      expect(useBlocks.getState().transitions).toMatchObject([
        { settings: null, notes: "Long blend", practiced: true },
      ]),
    );
    expect(
      within(join).queryByRole("button", { name: /Delete the saved/ }),
    ).not.toBeInTheDocument();

    // The setup joins the notes instead of starting a second transition.
    await saveAlphaIntoBravo(user);
    const [saved] = useBlocks.getState().transitions;
    expect(saved).toMatchObject({ notes: "Long blend", practiced: true });
    expect(saved.settings).not.toBeNull();
  });

  it("plans a set from blocks, in order", async () => {
    const { user } = await openWith(1, 2);
    await act(() => newBlock([3]));
    await user.click(screen.getByRole("button", { name: "New set" }));
    const name = await screen.findByRole("textbox", {
      name: "Planned set name",
    });
    expect(name).toHaveFocus();
    await user.keyboard("Friday{Enter}");
    await user.click(screen.getByRole("button", { name: "Add Block 1" }));
    await user.click(screen.getByRole("button", { name: "Add Block 2" }));
    expect(
      screen.getByRole("group", { name: "Mix Bravo into Charlie" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /Friday 2 blocks/ }),
    ).toHaveAttribute("aria-current", "page");

    await user.click(screen.getByRole("button", { name: "Move Block 2 up" }));
    expect(
      screen.getByRole("group", { name: "Mix Charlie into Alpha" }),
    ).toBeInTheDocument();
    const [one, two] = useBlocks.getState().blocks;
    await waitFor(async () =>
      expect(await backend.listSetPlans()).toMatchObject([
        { name: "Friday", blocks: [two.id, one.id] },
      ]),
    );

    await user.click(screen.getByRole("button", { name: "Remove Block 2" }));
    expect(useBlocks.getState().plans[0].blocks).toEqual([one.id]);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    expect(useBlocks.getState().plans[0].blocks).toEqual([two.id, one.id]);
  });

  it("takes a deleted block out of planned sets", async () => {
    const { user } = await openWith(1);
    const { id } = useBlocks.getState().blocks[0];
    await act(() => newSetPlan());
    act(() => addToSetPlan(useBlocks.getState().plans[0].id, id));
    act(() => selectBlock(id));
    await user.click(screen.getByRole("button", { name: "Delete…" }));
    await user.click(
      await screen.findByRole("button", { name: "Delete block" }),
    );
    await waitFor(() =>
      expect(useBlocks.getState().plans[0].blocks).toEqual([]),
    );
  });

  it("finds a saved drop by its time once a new analysis renumbers it", async () => {
    await openWith(1, 2);
    await act(() => loadDoublePair(1, 2, { autoplay: false }));
    const [drop] = useQuickDouble.getState().plan!.deck_a.anchors;
    const saved = (await act(() => saveDouble()))!;
    backend.doublePrepare.mockClear();
    await act(() =>
      openTransition({
        ...saved,
        settings: {
          ...saved.settings!,
          point_a: { ...saved.settings!.point_a, anchor_id: "drop-9" },
        },
      }),
    );
    expect(backend.doublePrepare.mock.lastCall?.[0]).toMatchObject({
      anchor_a_id: drop.id,
    });
    expect(screen.queryByText(/isn't where it was/)).not.toBeInTheDocument();
  });

  it("continues a block that ends with Deck A's track", async () => {
    const { user } = await openWith(3, 1);
    await saveAlphaIntoBravo(user);
    await user.click(screen.getByRole("button", { name: "Add to block…" }));
    await user.click(screen.getByRole("menuitem", { name: "Block 1" }));
    await waitFor(() => expect(order()).toEqual([3, 1, 2]));
    const saved = useBlocks.getState().transitions[0];
    expect(useBlocks.getState().blocks[0].tracks[1].transition_id).toBe(
      saved.id,
    );
    expect(useQuickDouble.getState().plan).not.toBeNull();
  });

  it("adds tracks to a block from a track list", async () => {
    const { user } = await openWith(1);
    act(() => setView("library"));
    await user.pointer({
      keys: "[MouseRight]",
      target: screen.getByRole("row", { name: /Bravo/ }),
    });
    await user.click(screen.getByRole("menuitem", { name: "Add to Block…" }));
    await user.click(await screen.findByRole("menuitem", { name: "Block 1" }));
    await waitFor(() => expect(order()).toEqual([1, 2]));
  });

  it("rates a track's energy and draws it over time", async () => {
    backend.trackSections.mockResolvedValue([
      {
        track_id: 1,
        sections: [{ start_sec: 0, end_sec: 60, kind: "drop", energy: 1 }],
      },
    ]);
    const { user } = await openWith(1, 2);
    const chart = screen.getByRole("region", { name: "Energy over time" });
    expect(chart).toHaveTextContent("2 tracks have no energy level");
    expect(await within(chart).findByText("Drop")).toBeInTheDocument();
    expect(chart).toHaveTextContent("1 track has no track map");

    await user.selectOptions(
      screen.getByRole("combobox", { name: "Energy of Alpha" }),
      "5",
    );
    expect(chart).toHaveTextContent("1 track has no energy level");
    await waitFor(() =>
      expect(backend.setTrackEnergy).toHaveBeenCalledWith([1], 5),
    );
  });

  it("shows the saved energy level again when a change fails", async () => {
    const { user } = await openWith(1);
    backend.setTrackEnergy.mockRejectedValueOnce({
      code: "database",
      message: "disk full",
    });
    const select = screen.getByRole("combobox", { name: "Energy of Alpha" });
    await user.selectOptions(select, "4");
    expect(await screen.findByText(/disk full/)).toBeInTheDocument();
    await waitFor(() => expect(select).toHaveValue(""));
  });

  it("sets energy from a track list, and undoes it", async () => {
    const { user } = await openWith(1);
    await act(() => setEnergy([2], 2).then(() => {}));
    act(() => setView("library"));
    await user.pointer({
      keys: "[MouseRight]",
      target: screen.getByRole("row", { name: /Bravo/ }),
    });
    await user.click(screen.getByRole("menuitem", { name: "Set Energy…" }));
    await user.click(await screen.findByRole("menuitem", { name: "Energy 4" }));
    await user.click(await screen.findByRole("button", { name: "Undo" }));
    await waitFor(async () =>
      expect(await backend.listTrackEnergy()).toEqual([
        { track_id: 2, level: 2 },
      ]),
    );
  });

  it("puts a block whose mix was practiced first among those that follow", async () => {
    const { user } = await openWith(3);
    await act(() => newBlock([2]));
    await act(() => annotatePair(1, 2, undefined, { practiced: true }));
    await act(() => newBlock([1]));
    const list = screen.getByRole("region", { name: "Blocks that can follow" });
    const names = within(list)
      .getAllByRole("button")
      .map((button) => button.getAttribute("aria-label"));
    expect(names).toEqual(["Open Block 2", "Open Block 1"]);
    await user.click(screen.getByRole("button", { name: "Open Block 2" }));
    expect(order()).toEqual([3]);
    expect(screen.getByRole("textbox", { name: "Block name" })).toHaveValue(
      "Block 2",
    );
  });

  it("deletes a block only once confirmed", async () => {
    const { user } = await openWith(1);
    await user.click(screen.getByRole("button", { name: "Delete…" }));
    await user.click(
      await screen.findByRole("button", { name: "Delete block" }),
    );
    await waitFor(() => expect(useBlocks.getState().blocks).toEqual([]));
  });

  it("updates the transition being edited, or saves a second one", async () => {
    const { user } = await renderApp();
    await saveAlphaIntoBravo(user);
    const ids = () => useBlocks.getState().transitions.map(({ id }) => id);
    const [first] = ids();

    // Moving a point still updates the one being edited.
    await user.click(
      screen.getByRole("button", { name: "Move Deck A point 1 bar later" }),
    );
    expect(await screen.findByText("Unsaved changes")).toBeInTheDocument();
    await user.click(
      await screen.findByRole("button", { name: "Update transition" }),
    );
    await waitFor(() =>
      expect(screen.queryByText("Unsaved changes")).not.toBeInTheDocument(),
    );
    expect(ids()).toEqual([first]);
    expect(
      useBlocks.getState().transitions[0].settings?.point_a.anchor_id,
    ).toMatch(/^at:/);

    await user.click(screen.getByRole("button", { name: "Save as new" }));
    await waitFor(() => expect(ids()).toHaveLength(2));
  });

  it("asks before loading another pair would lose changes", async () => {
    const { user } = await renderApp();
    await saveAlphaIntoBravo(user);
    await user.keyboard("x");

    await user.keyboard("j");
    await user.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(useQuickDouble.getState().trackBId).toBe(2);
    expect(useQuickDouble.getState().bassOwner).toBe("b");

    await user.keyboard("j");
    await user.click(
      await screen.findByRole("button", { name: "Discard changes" }),
    );
    await waitFor(() => expect(useQuickDouble.getState().trackBId).not.toBe(2));
  });

  it("tries other tracks without asking while nothing is saved", async () => {
    const { user } = await renderApp();
    await act(async () => {
      setView("double");
      await loadDoublePair(1, 2, { autoplay: false });
    });
    await user.keyboard("x");
    await user.keyboard("j");
    await waitFor(() => expect(useQuickDouble.getState().trackBId).not.toBe(2));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("goes from a block to the editor and back with nothing saved yet", async () => {
    const { user } = await openWith(1, 2);
    const join = screen.getByRole("group", { name: "Mix Alpha into Bravo" });
    await user.click(
      within(join).getByRole("button", { name: "Edit transition" }),
    );
    await user.click(
      await screen.findByRole("button", { name: "Save transition" }),
    );
    await waitFor(() =>
      expect(useBlocks.getState().blocks[0].tracks[0].transition_id).toBe(
        useBlocks.getState().transitions[0]?.id,
      ),
    );
    await user.click(screen.getByRole("button", { name: /^Back to / }));
    expect(useUi.getState().view).toBe("blocks");
  });

  it("changes the kind and length of a saved transition in its row", async () => {
    const { user } = await openWith(1, 2);
    await saveAlphaIntoBravo(user);
    act(() => setView("blocks"));
    const pair = "transition from Alpha into Bravo";
    await user.selectOptions(
      screen.getByRole("combobox", { name: `Length of the ${pair}` }),
      "32",
    );
    await user.selectOptions(
      screen.getByRole("combobox", { name: `Kind of ${pair}` }),
      "filter_sweep",
    );
    await waitFor(() =>
      expect(
        useBlocks.getState().transitions[0].settings!.transition,
      ).toMatchObject({ preset: "filter_sweep", duration_bars: 32 }),
    );
    expect(useBlocks.getState().transitions).toHaveLength(1);
    // Quick Double has the same one open, with nothing left to save.
    expect(useQuickDouble.getState().transition).toMatchObject({
      preset: "filter_sweep",
      duration_bars: 32,
    });
    expect(hasUnsavedChanges(useQuickDouble.getState())).toBe(false);
  });

  it("offers Undo for a kind changed in the row, restoring the tuned effects", async () => {
    const { user } = await openWith(1, 2);
    await saveAlphaIntoBravo(user);
    act(() => patchTransition({ filter_sweep: 0.9, reverb_wet: 0.33 }));
    await act(async () => void (await saveDouble()));
    const before = useBlocks.getState().transitions[0].settings!;
    act(() => setView("blocks"));
    await user.selectOptions(
      screen.getByRole("combobox", {
        name: "Kind of transition from Alpha into Bravo",
      }),
      "echo_out_wash",
    );
    await waitFor(() =>
      expect(
        useBlocks.getState().transitions[0].settings!.transition.preset,
      ).toBe("echo_out_wash"),
    );
    act(() => undoLatest());
    await waitFor(() =>
      expect(useBlocks.getState().transitions[0].settings).toEqual(before),
    );
    expect(useQuickDouble.getState().transition).toEqual(before.transition);
  });

  it("leaves unsaved changes in Quick Double alone when the row changes", async () => {
    const { user } = await openWith(1, 2);
    await saveAlphaIntoBravo(user);
    act(() => patchTransition({ filter_sweep: 0.9 }));
    const unsaved = useQuickDouble.getState().transition;
    act(() => setView("blocks"));
    await user.selectOptions(
      screen.getByRole("combobox", {
        name: "Length of the transition from Alpha into Bravo",
      }),
      "32",
    );
    await waitFor(() =>
      expect(
        useBlocks.getState().transitions[0].settings!.transition.duration_bars,
      ).toBe(32),
    );
    expect(useQuickDouble.getState().transition).toEqual(unsaved);
    expect(hasUnsavedChanges(useQuickDouble.getState())).toBe(true);
  });

  it("counts a changed audition window as a change to save", async () => {
    const { user } = await openWith(1, 2);
    await saveAlphaIntoBravo(user);
    act(() => setDoublePostDropBars(48));
    await waitFor(() =>
      expect(hasUnsavedChanges(useQuickDouble.getState())).toBe(true),
    );
  });
});
