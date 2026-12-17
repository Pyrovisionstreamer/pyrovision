import { defineConfig } from "vite";

// Tauri serves dist/ in release builds and the dev server (port 1420) in `tauri dev`.
export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    outDir: "dist",
    target: "es2022",
    sourcemap: false,
  },
});
