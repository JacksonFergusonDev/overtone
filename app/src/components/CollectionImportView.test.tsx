import { screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { CollectionRules } from "../bindings/CollectionRules";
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
    async (source: string, rules: CollectionRules | null) =>
      mockCollectionReview(source, rules ?? undefined, rules ? 2 : 1),
  );
  backend.importCollection.mockResolvedValue({
    indexed: 11,
    assigned: 6,
    saved_rules: true,
    backup: null,
  });

  const { user } = await renderApp();
  await user.click(screen.getByRole("button", { name: "Import Collection" }));
  await user.click(screen.getByRole("button", { name: "Choose folder" }));
  const apply = await screen.findByRole("button", { name: "Apply import" });
  expect(apply).toBeEnabled();

  await user.click(
    screen.getByText("everything else / my favourite under 2 folders"),
  );
  await user.selectOptions(
    screen.getByRole("combobox", { name: "Batch action for my favourite" }),
    "flatten",
  );
  expect(apply).toBeDisabled();
  expect(backend.importCollection).not.toHaveBeenCalled();

  await user.click(screen.getByRole("button", { name: "Refresh preview" }));
  expect(backend.previewCollection).toHaveBeenLastCalledWith(
    "/mock/Collection",
    expect.objectContaining({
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
  );
  await user.click(apply);
  expect(backend.importCollection).toHaveBeenCalledExactlyOnceWith(2);
  expect(
    await screen.findByText("11 tracks indexed · 6 vibe assignments added"),
  ).toBeInTheDocument();
});
