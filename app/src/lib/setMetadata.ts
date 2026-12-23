import type { AudioProperties } from "../bindings/AudioProperties";

const tiers = ["Poor", "Decent", "Great", "Excellent"] as const;
const stereoThresholds = {
  opus: [64, 96, 128],
  aac: [96, 128, 256],
  mp3: [128, 192, 256],
} as const;

export function encodingTier(properties: AudioProperties) {
  const { format, channels, bitrate_kbps: bitrate } = properties;
  if (bitrate === null || bitrate <= 0 || (channels !== 1 && channels !== 2))
    return;
  if (format !== "opus" && format !== "aac" && format !== "mp3") return;
  const rate = channels === 1 ? bitrate * 2 : bitrate;
  return tiers[
    stereoThresholds[format].filter((floor) => rate >= floor).length
  ];
}

export function webUrl(value: string): string | undefined {
  try {
    const url = new URL(value);
    if (
      (url.protocol === "https:" || url.protocol === "http:") &&
      !url.username &&
      !url.password
    )
      return url.href;
  } catch {
    // Keep malformed URLs as plain text.
  }
}

export function trackSearches(title: string) {
  const query = encodeURIComponent(title.trim());
  const appleMusic = `https://music.apple.com/search?term=${query}`;
  return [
    ["SoundCloud", `https://soundcloud.com/search/sounds?q=${query}`, false],
    ["Spotify", `https://open.spotify.com/search/${query}`, true],
    ["Apple Music", appleMusic, true],
    ["Apple Music on web", appleMusic, false],
  ] as const;
}

/** Remove a duplicate source token, including the separator downloaders append. */
export function descriptionWithoutSource(description: string, source?: string) {
  if (!source) return description.trim();
  return description
    .split(/\r?\n/)
    .flatMap((line) => {
      if (
        webUrl(
          line.trim().replace(/^(?:source|url|original link)\s*:\s*/i, ""),
        ) === source
      )
        return [];
      return [
        line
          .replace(/;?https?:\/\/[^\s<>"']+/g, (token) =>
            webUrl(token.replace(/^;/, "")) === source ? "" : token,
          )
          .trimEnd(),
      ];
    })
    .join("\n")
    .trim();
}
