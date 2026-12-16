import type { PairingPayload, Track } from "./types";

/** Whether the track's file is on a paired desktop, not on this device. */
export function isDesktopTrack(track: Track): boolean {
  return track.path.startsWith("companion://");
}

/** What a phone reads from the QR code on a Mac's screen. */
export interface PairingLink {
  hostId: string;
  code: string;
  /** The Mac's addresses, in the order to try them. */
  urls: string[];
}

const LINK_PREFIX = "overtone://pair?";

/** The text of a pairing QR code. Addresses leave out `http://` to keep it small. */
export function pairingLink(
  pairing: Pick<PairingPayload, "host_id" | "code" | "urls">,
): string {
  const params = new URLSearchParams({
    host: pairing.host_id,
    code: pairing.code,
  });
  for (const url of pairing.urls) {
    params.append("url", url.replace(/^http:\/\//, ""));
  }
  return LINK_PREFIX + params.toString();
}

/** Reads a scanned QR code, or returns `null` if it isn't a pairing code. */
export function parsePairingLink(text: string): PairingLink | null {
  if (!text.startsWith(LINK_PREFIX)) return null;
  const params = new URLSearchParams(text.slice(LINK_PREFIX.length));
  const hostId = params.get("host");
  const code = params.get("code");
  const urls = params.getAll("url").filter(Boolean);
  return hostId && code && urls.length > 0 ? { hostId, code, urls } : null;
}
