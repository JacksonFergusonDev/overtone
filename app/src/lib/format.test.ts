import { describe, expect, it } from "vitest";
import { formatBytes } from "./format";

describe("formatBytes", () => {
  it("uses megabytes below a gigabyte and gigabytes above", () => {
    expect(formatBytes(38_000_000)).toBe("36.2 MB");
    expect(formatBytes(5 * 1024 * 1024 * 1024)).toBe("5.0 GB");
  });
});
