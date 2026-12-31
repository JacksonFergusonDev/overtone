import { describe, expect, it } from "vitest";
import { formatAudio, formatBytes } from "./format";

describe("formatBytes", () => {
  it("uses decimal units, as Finder does", () => {
    expect(formatBytes(0)).toBe("0 KB");
    expect(formatBytes(12_345)).toBe("12 KB");
    expect(formatBytes(100_000)).toBe("0.1 MB");
    expect(formatBytes(38_000_000)).toBe("38.0 MB");
    expect(formatBytes(5_000_000_000)).toBe("5.0 GB");
  });

  it("shows a size that rounds up to the next unit in that unit", () => {
    expect(formatBytes(999_949_999)).toBe("999.9 MB");
    expect(formatBytes(999_950_000)).toBe("1.0 GB");
    expect(formatBytes(999_999_999, Math.floor)).toBe("999.9 MB");
    expect(formatBytes(99_499)).toBe("99 KB");
    expect(formatBytes(99_500)).toBe("0.1 MB");
    expect(formatBytes(99_999, Math.floor)).toBe("99 KB");
  });

  it("can round space needed up and space free down", () => {
    expect(formatBytes(1_210_000_000, Math.ceil)).toBe("1.3 GB");
    expect(formatBytes(1_290_000_000, Math.floor)).toBe("1.2 GB");
    expect(formatBytes(52_000_000, Math.ceil)).toBe("52.0 MB");
    expect(formatBytes(1_200, Math.ceil)).toBe("2 KB");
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
