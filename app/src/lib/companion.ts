import type { HostId } from "../bindings/HostId";
import type {
  CompanionOpKind,
  MaybeKnown,
  PairingPayload,
  Track,
} from "./types";

/** Whether the track's file is on a paired desktop, not on this device. */
export function isDesktopTrack(track: Track): boolean {
  return track.path.startsWith("companion://");
}

/** What a phone reads from the QR code on a Mac's screen. */
export interface PairingLink {
  hostId: HostId;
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

/** What a turned-down edit was, in words. `payload` is the edit as JSON. */
export function describeEdit(
  kind: MaybeKnown<CompanionOpKind>,
  payload: string,
): string {
  let edit: Record<string, unknown> = {};
  try {
    edit = JSON.parse(payload) as Record<string, unknown>;
  } catch {
    // Falls back to the kind alone.
  }
  const text = (key: string) =>
    typeof edit[key] === "string" ? edit[key] : "a Vibe";
  // The cast checks the names below. A kind from a newer version still gets
  // the default.
  switch (kind as CompanionOpKind) {
    case "vibe_assign":
      return `Add a track to ${text("vibe_slug")}`;
    case "vibe_unassign":
      return `Remove a track from ${text("vibe_slug")}`;
    case "vibe_create":
      return `Create the Vibe ${text("path")}`;
    case "vibe_rename":
      return `Rename ${text("old_slug")} to ${text("new_path")}`;
    case "vibe_delete":
      return `Delete ${text("slug")}`;
    case "set_review":
      return "Change a track's review";
    case "set_field_override":
      return `Set a track's ${text("field")}`;
    case "clear_field_override":
      return `Reset a track's ${text("field")}`;
    default:
      return "An edit";
  }
}
