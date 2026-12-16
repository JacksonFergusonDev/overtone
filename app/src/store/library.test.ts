import { afterEach, describe, expect, it, vi } from "vitest";
import * as platform from "../lib/platform";
import { backend } from "../test/backendMock";
import { importKeyBpm, resetLibrary } from "./library";

vi.mock("../lib/backend", () => import("../test/backendMock"));

afterEach(() => {
  resetLibrary();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

describe("importKeyBpm", () => {
  it("skips DJ software import on Android", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);

    await importKeyBpm();

    expect(backend.importKeyBpm).not.toHaveBeenCalled();
  });

  it("calls the backend on desktop", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(false);

    await importKeyBpm();

    expect(backend.importKeyBpm).toHaveBeenCalledOnce();
  });
});
