import type { MusicMap } from "../types";
import { describe, expect, it, vi } from "vitest";
import {
  NO_NATIVE_STAGE,
  NativeStage,
  type NativeStageBackend,
} from "./nativeStage";

const AREA = { x: 200, y: 0, width: 800, height: 600, page_height: 700 };

function backend(overrides: Partial<NativeStageBackend> = {}) {
  return {
    nativeVisualizers: vi.fn(async () => ["particles"]),
    showNativeVisualizer: vi.fn(async () => undefined),
    prepareNativeVisualizer: vi.fn(async () => undefined),
    moveNativeVisualizer: vi.fn(async () => undefined),
    hideNativeVisualizer: vi.fn(async () => undefined),
    nextNativeLook: vi.fn(async () => undefined),
    setNativeBeats: vi.fn(async () => undefined),
    setNativeTrack: vi.fn(async () => undefined),
    ...overrides,
  };
}

async function openStage(overrides?: Partial<NativeStageBackend>) {
  const calls = backend(overrides);
  const hide = vi.mocked(calls.hideNativeVisualizer);
  const onShown = vi.fn();
  const onUnavailable = vi.fn();
  const painted: (() => void)[] = [];
  const stage = new NativeStage(calls, onShown, onUnavailable, (then) =>
    painted.push(then),
  );
  await stage.open();
  stage.place(AREA);
  hide.mockClear();
  const paint = () => painted.splice(0).forEach((then) => then());
  return { calls, onShown, onUnavailable, paint, stage };
}

describe("NativeStage", () => {
  it("steps aside only once the picture is up", async () => {
    let up = () => {};
    const { calls, onShown, stage } = await openStage({
      showNativeVisualizer: vi.fn(
        () => new Promise<void>((resolve) => (up = resolve)),
      ),
    });
    stage.want("particles");
    stage.want("particles");
    expect(calls.showNativeVisualizer).toHaveBeenCalledTimes(1);
    expect(onShown).not.toHaveBeenCalled();
    up();
    await vi.waitFor(() => expect(onShown).toHaveBeenCalledWith(true));
  });

  it("tells Rust when Shuffle picked the visualizer, and only then", async () => {
    const { calls, stage } = await openStage({
      nativeVisualizers: vi.fn(async () => ["particles", "ink"]),
    });
    stage.want("particles");
    await vi.waitFor(() =>
      expect(calls.showNativeVisualizer).toHaveBeenCalledTimes(1),
    );
    stage.want("ink", true);
    await vi.waitFor(() =>
      expect(calls.showNativeVisualizer).toHaveBeenCalledTimes(2),
    );
    expect(vi.mocked(calls.showNativeVisualizer).mock.calls).toEqual([
      ["particles", AREA],
      ["ink", AREA, true],
    ]);
  });

  it("tells Rust when the person asked for less motion", async () => {
    const matchMedia = vi.fn((query: string) => ({
      matches: query.includes("prefers-reduced-motion"),
    }));
    vi.stubGlobal("matchMedia", matchMedia);
    try {
      const { calls, stage } = await openStage({
        nativeVisualizers: vi.fn(async () => ["particles"]),
      });
      stage.want("particles");
      await vi.waitFor(() =>
        expect(calls.showNativeVisualizer).toHaveBeenCalledTimes(1),
      );
      expect(vi.mocked(calls.showNativeVisualizer).mock.calls).toEqual([
        ["particles", AREA, false, true],
      ]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("prepares only the visualizer it is opened with", async () => {
    const calls = backend({
      nativeVisualizers: vi.fn(async () => ["particles", "ink"]),
    });
    await new NativeStage(calls, vi.fn()).open("ink");
    expect(vi.mocked(calls.prepareNativeVisualizer).mock.calls).toEqual([
      ["ink"],
    ]);
  });

  it("prepares nothing when the Visualizer opens it, or for a name it can't draw", async () => {
    const calls = backend();
    await new NativeStage(calls, vi.fn()).open();
    await new NativeStage(calls, vi.fn()).open("ink");
    expect(calls.prepareNativeVisualizer).not.toHaveBeenCalled();
  });

  it("waits for the latest request's picture, not an answer to a replaced one", async () => {
    const answers: (() => void)[] = [];
    const { onShown, paint, stage } = await openStage({
      showNativeVisualizer: vi.fn(
        () => new Promise<void>((resolve) => answers.push(resolve)),
      ),
    });
    stage.want("particles");
    stage.want(null);
    paint();
    stage.want("particles");
    // Rust answers the first request when the hide replaces it.
    answers[0]();
    await Promise.resolve();
    await Promise.resolve();
    expect(onShown).not.toHaveBeenCalledWith(true);
    answers[1]();
    await vi.waitFor(() => expect(onShown).toHaveBeenCalledWith(true));
  });

  it("ignores a failure of a request it has replaced", async () => {
    const answers: ((err?: Error) => void)[] = [];
    const { onShown, stage } = await openStage({
      nativeVisualizers: vi.fn(async () => ["particles", "ink"]),
      showNativeVisualizer: vi.fn(
        () =>
          new Promise<void>((resolve, reject) =>
            answers.push((err) => (err ? reject(err) : resolve())),
          ),
      ),
    });
    stage.want("particles");
    stage.want("ink");
    answers[0](new Error("lost the GPU"));
    answers[1]();
    await vi.waitFor(() => expect(onShown).toHaveBeenLastCalledWith(true));
    expect(stage.unavailable("particles")).toBeNull();
  });

  it("opens once, however many ask", async () => {
    const { calls, stage } = await openStage();
    await Promise.all([stage.open(), stage.open()]);
    expect(calls.nativeVisualizers).toHaveBeenCalledTimes(1);
  });

  it("says why when the next visualizer fails", async () => {
    const { onShown, stage } = await openStage({
      nativeVisualizers: vi.fn(async () => ["particles", "ink"]),
      showNativeVisualizer: vi.fn(async (name: string) => {
        if (name === "ink") throw new Error("lost the GPU");
      }),
    });
    stage.want("particles");
    await vi.waitFor(() => expect(onShown).toHaveBeenLastCalledWith(true));
    stage.want("ink");
    await vi.waitFor(() => expect(onShown).toHaveBeenLastCalledWith(false));
    expect(stage.draws("ink")).toBe(false);
    expect(stage.unavailable("ink")).toBe("lost the GPU");
    expect(stage.unavailable("particles")).toBeNull();
  });

  it("leaves other visualizers to the page", async () => {
    const { calls, stage } = await openStage();
    stage.want("pulsar");
    expect(stage.draws("pulsar")).toBe(false);
    expect(calls.showNativeVisualizer).not.toHaveBeenCalled();
  });

  it("hides a visualizer that was dropped while it started", async () => {
    let up = () => {};
    const { calls, onShown, stage } = await openStage({
      showNativeVisualizer: vi.fn(
        () => new Promise<void>((resolve) => (up = resolve)),
      ),
    });
    stage.want("particles");
    stage.want(null);
    up();
    await vi.waitFor(() =>
      expect(calls.hideNativeVisualizer).toHaveBeenCalledTimes(1),
    );
    expect(onShown).not.toHaveBeenCalled();
  });

  it("keeps the picture up until the page has painted over it", async () => {
    const { calls, onShown, paint, stage } = await openStage();
    stage.want("particles");
    await vi.waitFor(() => expect(onShown).toHaveBeenCalledWith(true));
    stage.want("pulsar");
    expect(onShown).toHaveBeenLastCalledWith(false);
    expect(calls.hideNativeVisualizer).not.toHaveBeenCalled();
    paint();
    expect(calls.hideNativeVisualizer).toHaveBeenCalledTimes(1);

    // Coming straight back leaves nothing to hide.
    stage.want("particles");
    stage.want("pulsar");
    stage.want("particles");
    paint();
    expect(calls.hideNativeVisualizer).toHaveBeenCalledTimes(1);
  });

  it("asks once when the GPU fails, and again only on retry", async () => {
    const { calls, onShown, onUnavailable, stage } = await openStage({
      showNativeVisualizer: vi.fn(async () => {
        // Tauri rejects with the command's error, which isn't an Error.
        throw { message: "no usable GPU" };
      }),
    });
    onUnavailable.mockClear();
    stage.want("particles");
    await vi.waitFor(() => expect(stage.draws("particles")).toBe(false));
    expect(stage.unavailable("particles")).toBe("no usable GPU");
    expect(onUnavailable).toHaveBeenCalledTimes(1);
    expect(onShown).not.toHaveBeenCalled();

    // The page asks every frame, which mustn't start it every frame.
    stage.want("particles");
    stage.want("particles");
    expect(calls.showNativeVisualizer).toHaveBeenCalledTimes(1);

    stage.retry();
    expect(stage.unavailable("particles")).toBeNull();
    stage.want("particles");
    await vi.waitFor(() =>
      expect(calls.showNativeVisualizer).toHaveBeenCalledTimes(2),
    );
  });

  it("says a system without a native stage can't draw them", async () => {
    const calls = backend({ nativeVisualizers: vi.fn(async () => []) });
    const onUnavailable = vi.fn();
    const stage = new NativeStage(calls, vi.fn(), onUnavailable);
    // Too soon to tell while it is still asking.
    expect(stage.unavailable("particles")).toBeNull();
    await stage.open();
    expect(onUnavailable).toHaveBeenCalledTimes(1);
    expect(stage.unavailable("particles")).toBe(NO_NATIVE_STAGE);
    expect(stage.draws("particles")).toBe(false);
  });

  it("says why asking failed, and asks again on retry", async () => {
    const nativeVisualizers = vi
      .fn<() => Promise<string[]>>()
      .mockRejectedValueOnce({ message: "visualizer lock poisoned" })
      .mockResolvedValue(["particles"]);
    const stage = new NativeStage(backend({ nativeVisualizers }), vi.fn());
    await stage.open();
    expect(stage.unavailable("particles")).toBe("visualizer lock poisoned");
    stage.retry();
    await vi.waitFor(() => expect(stage.draws("particles")).toBe(true));
    expect(stage.unavailable("particles")).toBeNull();
  });

  it("follows the page and skips moves that change nothing", async () => {
    const { calls, onShown, stage } = await openStage();
    stage.want("particles");
    await vi.waitFor(() => expect(onShown).toHaveBeenCalledWith(true));
    stage.place({ ...AREA });
    expect(calls.moveNativeVisualizer).not.toHaveBeenCalled();
    stage.place({ ...AREA, width: 900 });
    expect(calls.moveNativeVisualizer).toHaveBeenCalledWith({
      ...AREA,
      width: 900,
    });
  });

  it("names the playing track to Rust, once, and without reloading after a show", async () => {
    const { calls, stage } = await openStage();
    const map = {} as MusicMap;
    stage.setTrack(7, map);
    // Nothing is showing yet, so nothing is sent.
    expect(calls.setNativeTrack).not.toHaveBeenCalled();
    stage.want("particles");
    // On a show, Rust keeps a track it already has.
    await vi.waitFor(() =>
      expect(calls.setNativeTrack).toHaveBeenCalledWith(7, false),
    );
    stage.setTrack(7, map);
    stage.setTrack(7, map);
    expect(calls.setNativeTrack).toHaveBeenCalledTimes(1);
    stage.setTrack(null, undefined);
    await vi.waitFor(() =>
      expect(calls.setNativeTrack).toHaveBeenLastCalledWith(null, true),
    );
  });

  it("sends a map that replaces another for the same track, and one that arrives late", async () => {
    const { calls, stage } = await openStage();
    stage.want("particles");
    stage.setTrack(7, undefined);
    await vi.waitFor(() =>
      expect(calls.setNativeTrack).toHaveBeenCalledTimes(2),
    );
    // The first analysis lands.
    const first = {} as MusicMap;
    stage.setTrack(7, first);
    await vi.waitFor(() =>
      expect(calls.setNativeTrack).toHaveBeenCalledTimes(3),
    );
    // A refreshed map object for the same track reaches Rust too.
    stage.setTrack(7, { ...first });
    await vi.waitFor(() =>
      expect(calls.setNativeTrack).toHaveBeenCalledTimes(4),
    );
    expect(vi.mocked(calls.setNativeTrack).mock.calls.at(-1)).toEqual([
      7,
      true,
    ]);
    // Setting the same map object again does nothing.
    const refreshed = {} as MusicMap;
    stage.setTrack(7, refreshed);
    stage.setTrack(7, refreshed);
    await vi.waitFor(() =>
      expect(calls.setNativeTrack).toHaveBeenCalledTimes(5),
    );
  });

  it("sends the tracks in the order they changed, however slowly one loads", async () => {
    const order: (number | null)[] = [];
    let release = () => {};
    const slow = new Promise<void>((resolve) => (release = resolve));
    const { stage } = await openStage({
      setNativeTrack: vi.fn(async (id: number | null) => {
        if (id === 1) await slow;
        order.push(id);
      }),
    });
    stage.want("particles");
    await vi.waitFor(() => expect(order).toEqual([null]));
    stage.setTrack(1, undefined);
    stage.setTrack(2, undefined);
    release();
    await vi.waitFor(() => expect(order).toEqual([null, 1, 2]));
  });
});
