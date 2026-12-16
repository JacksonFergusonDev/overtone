import { useEffect, useRef, useState } from "react";
import { errorMessage } from "../lib/backend";

/** Pause between reads, so the camera preview stays smooth. */
const SCAN_INTERVAL_MS = 150;
/** Longest side of the image that is searched for a code. */
const SCAN_SIZE = 800;

function cameraProblem(error: unknown): string {
  const name = error instanceof DOMException ? error.name : "";
  if (name === "NotAllowedError") {
    return "Overtone can't use the camera. Allow it in Android's app settings, or enter the address and code instead.";
  }
  if (name === "NotFoundError" || name === "OverconstrainedError") {
    return "This device has no camera Overtone can use. Enter the address and code instead.";
  }
  return `Couldn't start the camera: ${errorMessage(error)}`;
}

/** Copies the middle square of the current frame, the part the preview shows. */
function grabFrame(
  video: HTMLVideoElement,
  canvas: HTMLCanvasElement,
): ImageData | null {
  const side = Math.min(video.videoWidth, video.videoHeight);
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (side === 0 || !context) return null;
  const size = Math.min(side, SCAN_SIZE);
  canvas.width = size;
  canvas.height = size;
  const left = (video.videoWidth - side) / 2;
  const top = (video.videoHeight - side) / 2;
  context.drawImage(video, left, top, side, side, 0, 0, size, size);
  return context.getImageData(0, 0, size, size);
}

/**
 * Reads QR codes with the back camera. `onScan` gets each code's text and
 * returns what is wrong with it, or `null` to accept it, which ends the scan.
 */
export function QrScanner({
  title,
  hint,
  onScan,
  onClose,
}: {
  title: string;
  hint: string;
  onScan: (text: string) => string | null;
  onClose: () => void;
}) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const handlers = useRef({ onScan, onClose });
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    handlers.current = { onScan, onClose };
  });

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    cancelRef.current?.focus();
    return () => previous?.focus?.();
  }, []);

  useEffect(() => {
    let stopped = false;
    let stream: MediaStream | null = null;
    let timer: number | undefined;
    const canvas = document.createElement("canvas");

    const run = async () => {
      if (!navigator.mediaDevices?.getUserMedia) {
        throw new DOMException("no camera API", "NotFoundError");
      }
      const [{ readQrCode }, camera] = await Promise.all([
        import("../lib/qr"),
        navigator.mediaDevices
          .getUserMedia({
            video: {
              facingMode: "environment",
              width: { ideal: 1280 },
              height: { ideal: 720 },
            },
          })
          .then((opened) => {
            // The scanner may have closed while Android asked for permission.
            stream = opened;
            if (stopped) stop();
            return opened;
          }),
      ]);
      const video = videoRef.current;
      if (stopped || !video) return;
      video.srcObject = camera;
      await video.play();

      const scan = async () => {
        const frame = grabFrame(video, canvas);
        const text = frame && (await readQrCode(frame));
        if (stopped) return;
        if (text) {
          const refusal = handlers.current.onScan(text);
          if (refusal === null) {
            stop();
            return;
          }
          setProblem(refusal);
        }
        timer = window.setTimeout(() => scan().catch(fail), SCAN_INTERVAL_MS);
      };
      await scan();
    };

    const stop = () => {
      stopped = true;
      window.clearTimeout(timer);
      stream?.getTracks().forEach((track) => track.stop());
    };
    const fail = (error: unknown) => {
      if (stopped) return;
      stop();
      setProblem(cameraProblem(error));
    };
    // Android's permission prompt can hide the page, so only a running camera
    // ends the scan here.
    const onVisibility = () => {
      if (document.hidden && stream) handlers.current.onClose();
    };

    document.addEventListener("visibilitychange", onVisibility);
    run().catch(fail);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      stop();
    };
  }, []);

  return (
    <div
      className="overlay qr-overlay"
      onMouseDown={(event) => event.target === event.currentTarget && onClose()}
    >
      <div
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="qr-title"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            onClose();
          }
        }}
      >
        <h2 id="qr-title">{title}</h2>
        <p className="dim">{hint}</p>
        <video ref={videoRef} className="qr-preview" muted playsInline />
        {problem && <p role="alert">{problem}</p>}
        <div className="dialog-actions">
          <button
            ref={cancelRef}
            type="button"
            className="btn"
            onClick={onClose}
          >
            Cancel
          </button>
        </div>
      </div>
    </div>
  );
}
