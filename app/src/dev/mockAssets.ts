import { setAssetResolvers } from "../api/invoke";
import { levelColour } from "../lib/spectrogramAxes";

/** Path prefix the mock backend uses for files that don't exist. */
export const MOCK_PATH_PREFIX = "mock://";

/** Half a second of 8 kHz mono 8-bit silence. */
export const MOCK_SILENT_WAV = (() => {
  const samples = 4000;
  const bytes = new Uint8Array(44 + samples).fill(128);
  const view = new DataView(bytes.buffer);
  const text = (offset: number, value: string) => {
    for (let i = 0; i < value.length; i += 1) {
      bytes[offset + i] = value.charCodeAt(i);
    }
  };
  text(0, "RIFF");
  view.setUint32(4, 36 + samples, true);
  text(8, "WAVE");
  text(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); // PCM
  view.setUint16(22, 1, true); // mono
  view.setUint32(24, 8000, true);
  view.setUint32(28, 8000, true);
  view.setUint16(32, 1, true);
  view.setUint16(34, 8, true);
  text(36, "data");
  view.setUint32(40, samples, true);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return `data:audio/wav;base64,${btoa(binary)}`;
})();

export function mockSpectrogramDataUrl(path: string): string {
  // `mock://spectrogram/<id>-<lin|log>?cutoff=<hz>` draws a dark image whose
  // energy stops at the cutoff, like a real lossy transcode.
  const cutoff = Number(/cutoff=(\d+)/.exec(path)?.[1] ?? 22050);
  const edge = Math.max(0, Math.min(1, 1 - cutoff / 22050)) * 100;
  const stop = (offset: number, db: number) => {
    const [r, g, b] = levelColour(db);
    return `<stop offset="${offset}%" stop-color="rgb(${r},${g},${b})"/>`;
  };
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="400" ` +
    `preserveAspectRatio="none"><defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1">` +
    stop(0, -115) +
    stop(edge, -112) +
    stop(Math.min(100, edge + 3), -72) +
    stop(100, -38) +
    `</linearGradient></defs>` +
    `<rect width="1200" height="400" fill="url(#g)"/></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

/** Wires synthetic `mock://` audio and spectrogram URLs into `api/invoke`. */
export function installMockAssetResolvers(): void {
  setAssetResolvers({
    audio: (path) =>
      path.startsWith(MOCK_PATH_PREFIX) ? MOCK_SILENT_WAV : null,
    image: (path) =>
      path.startsWith(MOCK_PATH_PREFIX) ? mockSpectrogramDataUrl(path) : null,
  });
}
