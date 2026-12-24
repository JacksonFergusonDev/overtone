import { screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { CollectionCandidate } from "../bindings/CollectionCandidate";
import type { CollectionSource } from "../bindings/CollectionSource";
import { mockCollectionReview } from "../dev/collectionMock";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

it("requires a fresh preview after a batch edit and applies the approved revision", async () => {
  backend.previewCollection.mockImplementation(
    async (sources: CollectionSource[], combine: string[]) =>
      mockCollectionReview(sources, combine, sources[0].rules ? 2 : 1),
  );
  backend.importCollection.mockResolvedValue({
    indexed: 11,
    assigned: 6,
    saved_rules: true,
    warnings: [],
    backup: null,
  });

  const { user } = await renderApp();
  const sidebar = screen.getByRole("navigation", { name: "Main" });
  const importButton = within(sidebar).getByRole("button", {
    name: "Import Collection",
  });
  await user.click(importButton);
  expect(importButton).toHaveAttribute("aria-current", "page");
  await user.click(screen.getByRole("button", { name: "Add music folders" }));
  const apply = await screen.findByRole("button", { name: "Apply import" });
  expect(apply).toBeEnabled();

  expect(
    screen
      .getByText("everything else / my favourite under 2 folders")
      .closest("details"),
  ).toHaveAttribute("open");
  await user.selectOptions(
    screen.getByRole("combobox", { name: "Batch action for my favourite" }),
    "flatten",
  );
  expect(
    screen.getByRole("combobox", { name: "Batch action for my favourite" }),
  ).toHaveValue("flatten");
  expect(
    screen.getAllByRole("button", { name: /My Favourite Skip level/ }),
  ).toHaveLength(2);
  expect(apply).toBeDisabled();
  expect(backend.importCollection).not.toHaveBeenCalled();

  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Apply import" })).toBeEnabled(),
  );
  expect(backend.previewCollection).toHaveBeenLastCalledWith(
    [
      expect.objectContaining({
        path: "/mock/Collection",
        rules: expect.objectContaining({
          folders: expect.objectContaining({
            "DnB/My Favourite": {
              action: { kind: "flatten", assign_direct: false },
              also: null,
            },
            "Bass/My Favourite": {
              action: { kind: "flatten", assign_direct: false },
              also: null,
            },
          }),
        }),
      }),
    ],
    [],
    false,
  );
  await user.click(apply);
  expect(backend.importCollection).toHaveBeenCalledExactlyOnceWith(2);
  expect(
    await screen.findByText("11 tracks indexed · 6 vibe assignments added"),
  ).toBeInTheDocument();
});

it("treats alias suggestions as edits that need a reviewed preview", async () => {
  backend.previewCollection.mockImplementation(
    async (sources: CollectionSource[], combine: string[]) =>
      mockCollectionReview(sources, combine, sources[0].rules ? 2 : 1),
  );
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  await user.click(screen.getByRole("button", { name: "Add music folders" }));
  await user.click(await screen.findByRole("button", { name: "List" }));
  const alias = await screen.findByRole("button", {
    name: "Known genre alias · Use Drum and Bass",
  });
  await user.click(alias);
  expect(screen.getByRole("button", { name: "Apply import" })).toBeDisabled();
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Apply import" })).toBeEnabled(),
  );
  expect(backend.previewCollection).toHaveBeenLastCalledWith(
    [
      expect.objectContaining({
        path: "/mock/Collection",
        rules: expect.objectContaining({
          folders: {
            DnB: {
              action: { kind: "vibe", name: "Drum and Bass" },
              also: null,
            },
          },
        }),
      }),
    ],
    [],
    false,
  );
  expect(await screen.findByText("Create Drum and Bass")).toBeInTheDocument();
  expect(backend.importCollection).not.toHaveBeenCalled();
});

it("reviews a bulk match before applying a joint folder and crate import", async () => {
  backend.previewCollection.mockImplementation(async (sources, combine) =>
    mockCollectionReview(sources, combine),
  );
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  await user.click(screen.getByRole("button", { name: "Add music folders" }));
  expect(
    await screen.findByRole("checkbox", {
      name: "Mirror the folder tree by default",
    }),
  ).toBeChecked();
  await user.click(screen.getByRole("button", { name: "Add Serato crates" }));
  expect(
    await screen.findByRole("button", { name: "Use 1 vibe match" }),
  ).toBeVisible();
  const sources = screen.getByRole("group", { name: "Selected sources" });
  await user.click(
    within(sources).getByRole("button", { name: /Music folders/ }),
  );
  expect(screen.getByRole("region", { name: "Folder tree" })).toBeVisible();
  await user.click(
    within(sources).getByRole("button", { name: /Serato crates/ }),
  );
  expect(screen.getByTitle("D&B")).toHaveTextContent("Vibe match");
  expect(screen.getByTitle("After Hours")).toHaveTextContent("Separate vibe");
  await user.click(screen.getByTitle("D&B"));
  expect(
    screen.getByText(/Genre alias · 3 of 3 tracks shared with DnB/),
  ).toBeVisible();
  const crateTree = screen.getByRole("region", { name: "Crate tree" });
  expect(
    within(crateTree).getByRole("combobox", {
      name: "Import action for D&B",
    }),
  ).toHaveValue("pending");
  await user.click(screen.getByRole("button", { name: "Use 1 vibe match" }));
  await user.click(
    screen.getByRole("button", { name: "Create 1 separate vibe" }),
  );
  expect(screen.getByRole("button", { name: "Apply import" })).toBeDisabled();
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Apply import" })).toBeEnabled(),
  );
  expect(backend.previewCollection).toHaveBeenLastCalledWith(
    [
      expect.objectContaining({ kind: "folder", path: "/mock/Collection" }),
      expect.objectContaining({
        kind: "serato",
        rules: {
          groups: {
            "After Hours.crate": { kind: "new", path: "After Hours" },
            "D&B.crate": expect.objectContaining({
              kind: "folder",
              root: "/mock/Collection",
            }),
          },
        },
      }),
    ],
    [],
    false,
  );
  expect(await screen.findByText(/^Assign to /)).toBeVisible();
  expect(screen.getByRole("button", { name: "Apply import" })).toBeEnabled();
});

it("waits for discovery and previews only the selected suggestion", async () => {
  let resolve!: (items: CollectionCandidate[]) => void;
  backend.discoverCollection.mockReturnValue(
    new Promise<CollectionCandidate[]>((done) => {
      resolve = done;
    }),
  );
  backend.previewCollection.mockImplementation(async (sources, combine) =>
    mockCollectionReview(sources, combine),
  );
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  expect(screen.getByText(/Searching for your Serato crates/)).toBeVisible();
  const path = "/scratch/_Serato_/Subcrates";
  resolve([
    { kind: "serato", path, count: 25, limited: false },
    { kind: "folder", path: "/scratch/Music", count: 1000, limited: true },
  ]);
  expect(await screen.findByText("Serato crates found!")).toBeVisible();
  expect(screen.getByText("25 crates")).toBeVisible();
  expect(screen.getByText(/At least .* audio files/)).toBeVisible();
  expect(backend.previewCollection).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Review crates" }));
  expect(backend.previewCollection).toHaveBeenCalledWith(
    [{ kind: "serato", path, rules: null }],
    [],
    false,
  );
  expect(backend.importCollection).not.toHaveBeenCalled();
});

it("lets you choose crates while the search is still running", async () => {
  backend.discoverCollection.mockReturnValue(new Promise(() => {}));
  backend.previewCollection.mockImplementation(async (sources, combine) =>
    mockCollectionReview(sources, combine),
  );
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  expect(screen.getByText(/Searching for your Serato crates/)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Add Serato crates" }));
  expect(
    await screen.findByRole("region", { name: "Crate tree" }),
  ).toBeVisible();
});

it("shows a mixed batch after overriding one node and retains edits in the list", async () => {
  backend.previewCollection.mockImplementation(async (sources, combine) =>
    mockCollectionReview(sources, combine),
  );
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  expect(await screen.findByText("No Serato crates found")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Add music folders" }));
  const batch = await screen.findByLabelText(
    "Batch action for everything else",
  );
  await user.selectOptions(batch, "skip");
  expect(batch).toHaveValue("skip");
  await user.click(screen.getByRole("button", { name: "Zoom out" }));
  expect(screen.getByText("80%")).toBeVisible();
  await user.click(screen.getByTitle("Bass/Everything Else"));
  await user.selectOptions(
    screen.getByLabelText("Import action for Bass/Everything Else"),
    "index_only",
  );
  expect(batch).toHaveValue("mixed");
  await user.click(screen.getByRole("button", { name: "List" }));
  expect(
    screen.getByLabelText("Import action for DnB/Everything Else"),
  ).toHaveValue("skip");
  expect(
    screen.getByLabelText("Import action for Bass/Everything Else"),
  ).toHaveValue("index_only");
});

it("hides skipped folders in both views and keeps the source rule separate", async () => {
  backend.previewCollection.mockImplementation(async (sources, combine) =>
    mockCollectionReview(sources, combine),
  );
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  await user.click(screen.getByRole("button", { name: "Add music folders" }));
  const batch = await screen.findByLabelText(
    "Batch action for everything else",
  );
  expect(screen.queryByTitle("Collection")).not.toBeInTheDocument();
  expect(screen.getByText(/Source folder rule/)).toBeVisible();
  await user.selectOptions(batch, "skip");
  const hide = screen.getByRole("checkbox", { name: "Hide skipped branches" });
  await user.click(hide);
  expect(screen.queryByTitle("Bass/Everything Else")).not.toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "List" }));
  expect(
    screen.queryByLabelText("Import action for Bass/Everything Else"),
  ).not.toBeInTheDocument();
  await user.click(hide);
  expect(
    screen.getByLabelText("Import action for Bass/Everything Else"),
  ).toHaveValue("skip");
});

it.each([
  ["Add Serato crates", "Crate tree", "After Hours"],
  ["Add Rekordbox XML", "Playlist tree", "Dance / After Hours"],
])("shows a tree and a list after choosing %s", async (button, tree, label) => {
  backend.previewCollection.mockImplementation(async (sources, combine) =>
    mockCollectionReview(sources, combine),
  );
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  await user.click(await screen.findByRole("button", { name: button }));
  expect(await screen.findByRole("region", { name: tree })).toBeVisible();
  await user.click(screen.getByTitle(label));
  const rule = screen.getByLabelText(`Import action for ${label}`);
  await user.selectOptions(rule, "index_only");
  await user.click(screen.getByRole("button", { name: "List" }));
  expect(screen.getByLabelText(`Import action for ${label}`)).toHaveValue(
    "index_only",
  );
  expect(screen.queryByRole("region", { name: tree })).not.toBeInTheDocument();
});

it("opens the affected folder when a preview reports a rule error", async () => {
  const issue = 'vibe names can\'t contain ":"';
  backend.previewCollection.mockImplementation(async (sources, combine) => {
    const review = mockCollectionReview(sources, combine);
    const folder = review.preview.folders[0];
    folder.issues = [`DnB · ${issue}`];
    folder.folders.find((row) => row.relative === "DnB")!.issue = issue;
    return review;
  });
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  await user.click(screen.getByRole("button", { name: "Add music folders" }));
  await user.type(await screen.findByRole("searchbox"), "Bass");
  await user.click(screen.getByRole("button", { name: "Edit rule" }));
  const tree = screen.getByRole("region", { name: "Folder tree" });
  await user.selectOptions(
    within(tree).getByLabelText("Import action for DnB"),
    "vibe",
  );
  expect(within(tree).getByLabelText("Vibe name for DnB")).toBeVisible();
});

it("keeps edits made while an automatic preview is in flight", async () => {
  const { user } = await renderApp();
  backend.previewCollection.mockImplementation(async (sources, combine) =>
    mockCollectionReview(sources, combine, 3),
  );
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  await user.click(screen.getByRole("button", { name: "Add music folders" }));
  const batch = await screen.findByLabelText(
    "Batch action for everything else",
  );
  let finish!: () => void;
  backend.previewCollection.mockImplementationOnce(
    (sources, combine) =>
      new Promise((resolve) => {
        finish = () => resolve(mockCollectionReview(sources, combine, 2));
      }),
  );
  await user.selectOptions(batch, "skip");
  await waitFor(() =>
    expect(backend.previewCollection).toHaveBeenCalledTimes(2),
  );
  await user.selectOptions(batch, "index_only");
  finish();
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Apply import" })).toBeEnabled(),
  );
  expect(batch).toHaveValue("index_only");
  expect(backend.previewCollection).toHaveBeenCalledTimes(3);
  expect(backend.importCollection).not.toHaveBeenCalled();
});

it("offers to continue from an earlier export and keeps synced playlists out", async () => {
  const xml = "/mock/rekordbox.xml";
  const earlier = "/mock/november.xml";
  backend.previewCollection.mockImplementation(async (sources, combine) => {
    const review = mockCollectionReview(sources, combine);
    const [source] = review.preview.sources;
    const playlists = review.preview.playlists[0]!;
    if (source.kind === "rekordbox" && !source.replaces) {
      playlists.earlier_exports = [{ path: earlier, playlists: 4 }];
    }
    playlists.groups.push({
      ...playlists.groups[0],
      key: JSON.stringify(["Overtone", "Dubs"]),
      label: "Overtone / Dubs",
      exported: true,
      can_create: false,
    });
    return review;
  });
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  await user.click(screen.getByRole("button", { name: "Add Rekordbox XML" }));
  expect(
    await screen.findByText(/1 playlist synced by Overtone is left out/),
  ).toBeVisible();
  expect(screen.getByText("1 playlist awaiting a decision")).toBeVisible();
  expect(screen.getByTitle("Overtone / Dubs")).toHaveTextContent(
    "Synced by Overtone",
  );
  await user.click(
    screen.getByRole("button", { name: /Continue from .*november\.xml/ }),
  );
  await waitFor(() =>
    expect(backend.previewCollection).toHaveBeenLastCalledWith(
      [{ kind: "rekordbox", path: xml, rules: null, replaces: earlier }],
      [],
      false,
    ),
  );
  expect(await screen.findByText(/^Continuing from /)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Start fresh instead" }));
  expect(
    await screen.findByRole("button", { name: /Continue from/ }),
  ).toBeVisible();
});

it("reads the sources again only when asked", async () => {
  backend.previewCollection.mockImplementation(async (sources, combine) =>
    mockCollectionReview(sources, combine),
  );
  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  await user.click(screen.getByRole("button", { name: "Add music folders" }));
  await user.selectOptions(
    await screen.findByLabelText("Batch action for everything else"),
    "skip",
  );
  await waitFor(() =>
    expect(backend.previewCollection).toHaveBeenCalledTimes(2),
  );
  expect(backend.previewCollection.mock.lastCall?.[2]).toBe(false);
  const refresh = screen.getByRole("button", { name: "Refresh preview" });
  await waitFor(() => expect(refresh).toBeEnabled());
  await user.click(refresh);
  expect(backend.previewCollection.mock.lastCall?.[2]).toBe(true);
});

it.each([
  [
    "adding",
    "Add music folders",
    [
      { kind: "serato", path: "/mock/_Serato_/Subcrates", rules: null },
      { kind: "folder", path: "/mock/Collection", rules: null },
    ],
  ],
  [
    "removing",
    "Remove source",
    [{ kind: "serato", path: "/mock/_Serato_/Subcrates", rules: null }],
  ],
])(
  "loads the saved rules when %s a source after an import",
  async (change, button, expected) => {
    backend.previewCollection.mockImplementation(async (sources, combine) =>
      mockCollectionReview(sources, combine),
    );
    backend.importCollection.mockResolvedValue({
      indexed: 3,
      assigned: 3,
      saved_rules: true,
      warnings: [],
      backup: null,
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: "Import Collection" }));
    await user.click(screen.getByRole("button", { name: "Add Serato crates" }));
    await screen.findByRole("region", { name: "Crate tree" });
    if (change === "removing") {
      await user.click(
        screen.getByRole("button", { name: "Add Rekordbox XML" }),
      );
      await screen.findByRole("region", { name: "Playlist tree" });
    }
    await user.click(
      screen.getByRole("button", { name: /^Create \d+ separate vibe/ }),
    );
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Apply import" }),
      ).toBeEnabled(),
    );
    await user.click(screen.getByRole("button", { name: "Apply import" }));
    await screen.findByText("3 tracks indexed · 3 vibe assignments added");
    await user.click(screen.getByRole("button", { name: button }));
    await screen.findByRole("button", { name: "Apply import" });
    expect(backend.previewCollection).toHaveBeenLastCalledWith(
      expected,
      [],
      false,
    );
  },
);
