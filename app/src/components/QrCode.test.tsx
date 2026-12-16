// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
import { render, screen } from "@testing-library/react";
import { prepareZXingModule, readBarcodes } from "zxing-wasm/reader";
import { expect, it } from "vitest";
import { pairingLink } from "../lib/companion";
import { QrCode } from "./QrCode";

const PIXELS_PER_MODULE = 4;

/** Draws the rendered SVG's modules, as a screen would show them. */
function rasterize(svg: Element): ImageData {
  const size = Number(svg.getAttribute("viewBox")?.split(" ")[2]);
  const width = size * PIXELS_PER_MODULE;
  const data = new Uint8ClampedArray(width * width * 4).fill(255);
  const path = svg.querySelector("path")?.getAttribute("d") ?? "";
  for (const [, x, y] of path.matchAll(/M(\d+) (\d+)/g)) {
    for (let dy = 0; dy < PIXELS_PER_MODULE; dy += 1) {
      for (let dx = 0; dx < PIXELS_PER_MODULE; dx += 1) {
        const px = Number(x) * PIXELS_PER_MODULE + dx;
        const py = Number(y) * PIXELS_PER_MODULE + dy;
        data.fill(0, (py * width + px) * 4, (py * width + px) * 4 + 3);
      }
    }
  }
  return { data, width, height: width, colorSpace: "srgb" } as ImageData;
}

it("draws a code the phone's scanner can read", async () => {
  const wasm = readFileSync(
    "node_modules/zxing-wasm/dist/reader/zxing_reader.wasm",
  ) as Uint8Array<ArrayBuffer>;
  prepareZXingModule({ overrides: { wasmBinary: wasm.slice().buffer } });
  const text = pairingLink({
    host_id: "3f0c8a52-6f0e-4c55-9d1b-0a4f6f1f2b7e",
    code: "123456",
    urls: ["http://192.168.1.42:4242", "http://100.101.102.103:4242"],
  });
  render(<QrCode text={text} label="Pairing QR code" />);
  const [found] = await readBarcodes(
    rasterize(screen.getByRole("img", { name: "Pairing QR code" })),
    { formats: ["QRCode"] },
  );
  expect(found?.text).toBe(text);
});
