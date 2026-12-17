import { describe, expect, it } from "vitest";
import { fileManagerName, keyLabel } from "./platform";
import { SHORTCUT_GROUPS } from "./shortcuts";

describe("keyLabel", () => {
  it("keeps Mac symbols on a Mac and spells the keys out elsewhere", () => {
    expect(keyLabel("⌘ K", true)).toBe("⌘ K");
    expect(keyLabel("⌘ K", false)).toBe("Ctrl K");
    expect(keyLabel("⌥ Shift ←", false)).toBe("Alt Shift ←");
    expect(keyLabel("⌥ 1 to ⌥ 9", false)).toBe("Alt 1 to Alt 9");
    expect(keyLabel("⌥3", false)).toBe("Alt 3");
  });

  it("leaves no Mac symbol in any shortcut", () => {
    const keys = SHORTCUT_GROUPS.flatMap((g) => g.shortcuts).flatMap(
      (s) => s.keys,
    );
    expect(keys.map((k) => keyLabel(k, false)).join()).not.toMatch(/[⌘⌥]/);
  });
});

it("names the file browser", () => {
  expect(fileManagerName(true)).toBe("Finder");
  expect(fileManagerName(false)).toBe("the file manager");
});
