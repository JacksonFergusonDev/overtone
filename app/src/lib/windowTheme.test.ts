// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
import { expect, it } from "vitest";
import { WINDOW_COLORS } from "./windowTheme";

const read = (path: string): string =>
  readFileSync(new URL(path, import.meta.url), "utf8");
const manifest = read("../styles.css");
const base = read("../styles/tokens.css");
const instrument = read("../themes/instrument.css");
const sleeve = read("../themes/sleeve.css");

/** The first `--bg` declared in a stylesheet: its theme's page color. */
function pageColor(css: string): string | undefined {
  return /--bg:\s*(#[0-9a-f]{6})/i.exec(css)?.[1].toLowerCase();
}

it("colors the window with each theme's page color", () => {
  expect(WINDOW_COLORS.overtone.background).toBe(pageColor(base));
  expect(WINDOW_COLORS.instrument.background).toBe(pageColor(instrument));
  expect(WINDOW_COLORS.sleeve.background).toBe(pageColor(sleeve));
});

it("gives the light theme a light window", () => {
  expect(sleeve).toMatch(/color-scheme:\s*light/);
  expect(WINDOW_COLORS.sleeve.scheme).toBe("light");
  expect(WINDOW_COLORS.instrument.scheme).toBe("dark");
});

it("defines semantic typography and deck-b tokens across themes", () => {
  for (const token of [
    "--deck-b",
    "--font-heading",
    "--heading-weight",
    "--heading-tracking",
    "--font-label",
    "--label-transform",
    "--label-tracking",
  ]) {
    expect(base).toContain(`${token}:`);
  }
  expect(instrument).toContain("--font-label:");
  expect(sleeve).toContain("--font-heading:");
  expect(sleeve).toContain("--deck-b:");
});

it("imports base tokens first and phone overrides last in styles.css", () => {
  const imports = [...manifest.matchAll(/@import\s+"([^"]+)";/g)].map(
    (m) => m[1],
  );
  expect(imports[0]).toBe("./styles/tokens.css");
  expect(imports).toContain("./styles/history.css");
  expect(imports[imports.length - 1]).toBe("./styles/phone.css");
});
