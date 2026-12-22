import { describe, expect, it } from "vitest";
import { formatAudio, formatBytes } from "./format";

describe("formatBytes", () => {
  it("uses megabytes below a gigabyte and gigabytes above", () => {
    expect(formatBytes(38_000_000)).toBe("36.2 MB");
    expect(formatBytes(5 * 1024 * 1024 * 1024)).toBe("5.0 GB");
  });
});

describe("formatAudio", () => {
  const props = {
    sample_rate_hz: 48_000,
    bit_depth: null,
    channels: 2,
    bitrate_kbps: 160,
    duration_ms: 1000,
  };

  it.each(["mp3", "aac", "opus", "vorbis"] as const)(
    "shows the bitrate of a lossy %s file",
    (format) => {
      expect(formatAudio({ ...props, format })).toEqual({
        label: format.toUpperCase(),
        detail: "160k",
      });
    },
  );

  it("shows the sample rate of a lossless file", () => {
    expect(formatAudio({ ...props, format: "flac" }).detail).toContain("48");
  });
});
