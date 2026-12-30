import { invoke } from "@tauri-apps/api/core";
import type { CheckProgress } from "../bindings/CheckProgress";
import type { CheckReport } from "../bindings/CheckReport";
import type { PlaybackState } from "../bindings/PlaybackState";
import type { SpectrogramImage } from "../bindings/SpectrogramImage";
import type { TrackForensics } from "../bindings/TrackForensics";
import type { WaveformPeaks } from "../bindings/WaveformPeaks";
import { channel } from "./invoke";

export const checkCommands = {
  /** Checks audio quality of files, folders, and archives without importing. */
  checkPaths: (
    paths: string[],
    onProgress?: (progress: CheckProgress) => void,
  ) =>
    invoke<CheckReport>("check_paths", {
      paths,
      onProgress: channel(onProgress),
    }),
  cancelCheck: () => invoke<void>("cancel_check"),
  clearCheck: () => invoke<void>("clear_check"),
  checkRenderSpectrogram: (itemId: number, log: boolean) =>
    invoke<SpectrogramImage>("check_render_spectrogram", { itemId, log }),
  checkForensics: (itemId: number) =>
    invoke<TrackForensics>("check_forensics", { itemId }),
  checkWaveform: (itemId: number) =>
    invoke<WaveformPeaks | null>("check_waveform", { itemId }),
  checkPlay: (itemId: number, autoplay: boolean) =>
    invoke<PlaybackState>("check_play", { itemId, autoplay }),
  checkRevealFile: (itemId: number) =>
    invoke<void>("check_reveal_file", { itemId }),
};
