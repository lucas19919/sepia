import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// In development the engine serves the API, and Vite serves the app. In production the engine serves both.
const engine = process.env.SEPIA_ENGINE ?? "http://127.0.0.1:8787";

export default defineConfig({
  plugins: [react()],
  build: {
    // One stylesheet, in the order main.tsx imports them: tokens and frame, then screens, then the kit. Split per chunk,
    // a lazy screen's styles would load before the screens' and change which rule wins.
    cssCodeSplit: false,
    rolldownOptions: {
      output: {
        // The libraries in one chunk the browser keeps across releases, rather than an icon to a chunk.
        codeSplitting: { groups: [{ name: "vendor", test: /node_modules/ }] },
      },
    },
  },
  server: {
    port: 5173,
    proxy: { "/api": engine, "/tools": engine },
  },
});
