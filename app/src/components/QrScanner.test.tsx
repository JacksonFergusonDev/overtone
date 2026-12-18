import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readQrCode } from "../lib/qr";
import { QrScanner } from "./QrScanner";

vi.mock("../lib/qr", () => ({ readQrCode: vi.fn() }));

const stopTrack = vi.fn();
const getUserMedia = vi.fn();

function open(onScan: (text: string) => string | null, onClose = vi.fn()) {
  render(
    <QrScanner title="Scan" hint="Point" onScan={onScan} onClose={onClose} />,
  );
  return onClose;
}

describe("QrScanner", () => {
  beforeEach(() => {
    stopTrack.mockReset();
    vi.mocked(readQrCode).mockReset().mockResolvedValue(null);
    getUserMedia
      .mockReset()
      .mockResolvedValue({ getTracks: () => [{ stop: stopTrack }] });
    Object.defineProperty(navigator, "mediaDevices", {
      configurable: true,
      value: { getUserMedia },
    });
    vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
    vi.spyOn(HTMLVideoElement.prototype, "videoWidth", "get").mockReturnValue(
      1280,
    );
    vi.spyOn(HTMLVideoElement.prototype, "videoHeight", "get").mockReturnValue(
      720,
    );
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
      drawImage: vi.fn(),
      getImageData: () => ({}),
    } as unknown as CanvasRenderingContext2D);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    Reflect.deleteProperty(navigator, "mediaDevices");
  });

  it("keeps scanning past other codes, then stops the camera", async () => {
    vi.useFakeTimers();
    vi.mocked(readQrCode)
      .mockResolvedValueOnce("other")
      .mockResolvedValue("mine");
    const onScan = vi.fn((text: string) => (text === "mine" ? null : "No."));
    open(onScan);
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(screen.getByRole("alert")).toHaveTextContent("No.");
    expect(stopTrack).not.toHaveBeenCalled();
    await act(() => vi.advanceTimersByTimeAsync(150));
    expect(onScan).toHaveBeenLastCalledWith("mine");
    expect(stopTrack).toHaveBeenCalledOnce();
  });

  it("says how to go on without camera access", async () => {
    getUserMedia.mockRejectedValue(new DOMException("no", "NotAllowedError"));
    const onClose = open(() => null);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /Allow it in Android's app settings/,
    );
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("turns off a camera that starts after the scanner closed", async () => {
    let allow: (stream: unknown) => void = () => undefined;
    getUserMedia.mockReturnValue(new Promise((resolve) => (allow = resolve)));
    const { unmount } = render(
      <QrScanner
        title="Scan"
        hint="Point"
        onScan={() => null}
        onClose={vi.fn()}
      />,
    );
    await waitFor(() => expect(getUserMedia).toHaveBeenCalled());
    unmount();
    await act(async () => allow({ getTracks: () => [{ stop: stopTrack }] }));
    expect(stopTrack).toHaveBeenCalled();
  });
});
