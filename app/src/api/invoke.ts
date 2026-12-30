import { Channel, convertFileSrc } from "@tauri-apps/api/core";
import type { CommandError } from "../bindings/CommandError";

/** Whether a rejected `invoke` value is the backend's structured error. */
export function isCommandError(value: unknown): value is CommandError {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as CommandError).code === "string" &&
    typeof (value as CommandError).message === "string"
  );
}

/** Human-readable text for anything an `invoke` call rejects with. */
export function errorMessage(error: unknown): string {
  if (isCommandError(error)) return error.message;
  if (error instanceof Error) return error.message;
  return String(error);
}

export type AssetResolver = (path: string) => string | null;

let audioResolver: AssetResolver | null = null;
let imageResolver: AssetResolver | null = null;

/**
 * Registers optional custom asset URL resolvers (used by browser dev mock mode
 * to handle synthetic `mock://` paths without shipping mock synthesis in
 * production).
 */
export function setAssetResolvers(resolvers: {
  audio?: AssetResolver | null;
  image?: AssetResolver | null;
}): void {
  if ("audio" in resolvers) audioResolver = resolvers.audio ?? null;
  if ("image" in resolvers) imageResolver = resolvers.image ?? null;
}

/** A URL an `<audio>` element can play for a library file. */
export function audioSrc(path: string): string {
  return audioResolver?.(path) ?? convertFileSrc(path);
}

/**
 * A URL an `<img>` can show for an image path returned by the backend, such
 * as `SpectrogramImage.path`.
 */
export function imageSrc(path: string): string {
  return imageResolver?.(path) ?? convertFileSrc(path);
}

/** A progress channel; the backend streams messages to `onMessage`. */
export function channel<T>(onMessage?: (message: T) => void): Channel<T> {
  const ch = new Channel<T>();
  if (onMessage) ch.onmessage = onMessage;
  return ch;
}
