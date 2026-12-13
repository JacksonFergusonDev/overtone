import { describe, expect, it } from "vitest";
import capability from "../../../src-tauri/capabilities/default.json";
import { VISUALIZER_CREDITS } from "./credits";

describe("visualizer credits", () => {
  it("links only to addresses the app may open", () => {
    const allowed = capability.permissions.flatMap((permission) =>
      typeof permission === "string" ? [] : permission.allow.map((a) => a.url),
    );
    const links = Object.values(VISUALIZER_CREDITS).map(({ url }) => url);
    expect(new Set(links)).toEqual(new Set(allowed));
  });
});
