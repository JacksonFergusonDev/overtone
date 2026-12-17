// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
import { expect, it } from "vitest";
import { WINDOW_COLORS } from "./windowTheme";

const read = (path: string): string =>
  readFileSync(new URL(path, import.meta.url), "utf8");
const base = read("../styles.css");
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
