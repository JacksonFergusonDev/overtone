import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
// @ts-expect-error type error without @types/node package
import process from "node:process";

const host = process.env.TAURI_DEV_HOST;

// `just dev` moves to another port when 1420 is taken. Vite allows one dev
// server per cache folder, so a server on another port gets its own.
// scripts/clear_conflicts.py tries a fixed list of ports and deletes the
// folders of any others, so there are at most a few of them.
const DEFAULT_PORT = 1420;
const port = Number(process.env.OVERTONE_DEV_PORT) || DEFAULT_PORT;

export default defineConfig(() => ({
  plugins: [react()],
  clearScreen: false,
  cacheDir:
    port === DEFAULT_PORT
      ? "node_modules/.vite"
      : `node_modules/.vite-port-${port}`,
  server: {
    port,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: port + 1,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
  },
}));
