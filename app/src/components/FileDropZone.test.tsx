import { act, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { backend, resetBackend } from "../test/backendMock";

vi.mock("../lib/backend", () => import("../test/backendMock"));

type DropHandler = (event: { payload: unknown }) => void;
let drop: DropHandler | undefined;
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: (handler: DropHandler) => {
      drop = handler;
      return Promise.resolve(() => undefined);
    },
  }),
}));

import { resetCheck } from "../store/check";
import { resetUi, setView, useUi } from "../store/ui";
import { FileDropZone } from "./FileDropZone";

describe("FileDropZone", () => {
  beforeEach(() => {
    resetBackend();
    resetCheck();
    resetUi();
    setView("library");
    Object.assign(window, { __TAURI_INTERNALS__: {} });
  });

  afterEach(() => {
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  });

  // Check explains that RAR archives must be extracted first.
  it.each(["/dj/pack.7z", "/dj/pack.RAR"])(
    "opens Check when %s is dropped on the library",
    async (path) => {
      render(<FileDropZone />);
      for (const type of ["enter", "drop"]) {
        act(() =>
          drop?.({
            payload: { type, paths: [path], position: { x: 0, y: 0 } },
          }),
        );
      }
      await waitFor(() =>
        expect(backend.checkPaths).toHaveBeenCalledWith(
          [path],
          expect.any(Function),
        ),
      );
      expect(useUi.getState().view).toBe("check");
      expect(backend.importPaths).not.toHaveBeenCalled();
    },
  );
});
