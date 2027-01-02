// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it } from "vitest";

describe("Quick Double styles", () => {
  afterEach(() => {
    document.head.innerHTML = "";
    document.body.innerHTML = "";
  });

  it("hides Play only inside the phone sheet, which has its own", () => {
    const style = document.createElement("style");
    style.textContent = readFileSync("src/styles/quick-double.css", "utf8");
    document.head.append(style);
    document.body.innerHTML = `
      <button class="qd-play-btn" id="bar">Play</button>
      <div class="qd-sheet"><button class="qd-play-btn" id="sheet">Play</button></div>`;
    const display = (id: string) =>
      getComputedStyle(document.getElementById(id)!).display;

    expect(display("bar")).not.toBe("none");
    expect(display("sheet")).toBe("none");
  });
});
