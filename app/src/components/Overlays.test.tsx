import { act, fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { chooseAction, confirmAction } from "../store/confirm";
import { useCheck } from "../store/check";
import { openModal, setView } from "../store/ui";
import type { CheckedFile } from "../lib/types";
import { quality } from "../test/fixtures";
import { resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

describe("modal dialogs", () => {
  it("keeps Tab inside a confirmation and closes on Escape from anywhere", async () => {
    const { user } = await renderApp();
    let answer!: Promise<boolean>;
    act(() => {
      answer = confirmAction({ title: "Sure?", body: "", confirmLabel: "Yes" });
    });
    const dialog = screen.getByRole("alertdialog");
    const yes = within(dialog).getByRole("button", { name: "Yes" });
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    expect(yes).toHaveFocus();
    await user.tab();
    expect(cancel).toHaveFocus();
    await user.tab({ shift: true });
    expect(yes).toHaveFocus();

    act(() => yes.blur());
    await user.tab();
    expect(cancel).toHaveFocus();
    act(() => cancel.blur());
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(await answer).toBe(false);
  });

  it("does the same for choices and the shortcuts list", async () => {
    const { user } = await renderApp();
    act(() => {
      void chooseAction({
        title: "Which?",
        body: "",
        choices: [{ value: "a", label: "A" }],
        dismissLabel: "Neither",
      });
    });
    expect(screen.getByRole("button", { name: "A" })).toHaveFocus();
    await user.tab();
    await user.tab();
    expect(screen.getByRole("button", { name: "A" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    act(() => openModal("shortcuts"));
    const close = within(screen.getByRole("dialog")).getByRole("button", {
      name: "Close",
    });
    // The list has focus and is the last stop, so Tab wraps to Close.
    await user.tab();
    expect(close).toHaveFocus();
    act(() => close.blur());
    await user.keyboard("?");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("leaves Escape to an input method that is composing text", async () => {
    await renderApp();
    act(() => openModal("palette"));
    const input = screen.getByRole("combobox");
    fireEvent.keyDown(input, { key: "Escape", isComposing: true });
    expect(input).toBeInTheDocument();
    fireEvent.keyDown(input, { key: "Escape" });
    expect(input).not.toBeInTheDocument();
  });

  it("keeps an inspected Check file as it is behind a dialog", async () => {
    const file = (id: number) =>
      ({
        id,
        path: `/tmp/${id}.flac`,
        display_path: `${id}.flac`,
        file_name: `${id}.flac`,
        archive_entry: null,
        duration_ms: 1000,
        file_size: 1,
        properties: {},
        tags: {},
        report: quality(),
      }) as unknown as CheckedFile;
    const { user } = await renderApp();
    act(() => {
      useCheck.setState({ items: [file(1), file(2)], inspectedId: 1 });
      setView("check");
    });
    act(() => openModal("shortcuts"));
    await user.keyboard("]");
    expect(useCheck.getState().inspectedId).toBe(1);
    await user.keyboard("{Escape}");
    expect(useCheck.getState().inspectedId).toBe(1);
    await user.keyboard("]");
    expect(useCheck.getState().inspectedId).toBe(2);
  });
});
