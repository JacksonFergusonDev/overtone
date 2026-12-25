/**
 * Which Apple on-device features this Mac can use. Every Apple feature stays
 * hidden until the backend answers, and afterwards unless it is `ready`.
 * Settings explains `setup` and `failed`; `unsupported` is never mentioned.
 */
import { create } from "zustand";
import { backend } from "../lib/backend";
import type { AppleFeatures } from "../lib/types";

/** What Overtone's own track map models download without Music Understanding. */
export const MAP_MODELS_SIZE = "158 MB";

export type AppleFeatureName = keyof AppleFeatures;

interface AppleState {
  features: AppleFeatures | null;
  checking: boolean;
}

export const useApple = create<AppleState>(() => ({
  features: null,
  checking: false,
}));

export function resetApple(): void {
  useApple.setState({ features: null, checking: false });
}

/**
 * Asks the backend, which probes the helper on its first call and answers
 * from memory after that. `refresh` probes again (Settings' "Check again").
 * A failure leaves everything hidden: an error here is never worth a toast.
 */
export async function loadAppleFeatures(refresh = false): Promise<void> {
  useApple.setState({ checking: true });
  try {
    const features = await backend.appleFeatures(refresh);
    useApple.setState({ features });
  } catch {
    // Keep whatever was known; features stay hidden if nothing was.
  } finally {
    useApple.setState({ checking: false });
  }
}

/** Whether an Apple feature can be offered. False until the probe answers. */
export function useAppleFeatureReady(name: AppleFeatureName): boolean {
  return useApple((s) => s.features?.[name].state === "ready");
}
