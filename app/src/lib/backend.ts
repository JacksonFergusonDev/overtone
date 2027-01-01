/**
 * The one place the UI reaches the backend, so tests can replace it with
 * `vi.mock("../lib/backend")` instead of mocking Tauri internals.
 */
import {
  audioSrc,
  commands,
  errorMessage,
  imageSrc,
  isCommandError,
} from "../api";

export type Backend = typeof commands;

export const backend: Backend = { ...commands };

/** Replaces the active backend implementation (used by browser dev mode). */
export function setBackend(replacement: Backend): void {
  Object.assign(backend, replacement);
}

export { audioSrc, errorMessage, imageSrc, isCommandError };
