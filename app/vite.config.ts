import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, gzipSync } from "node:zlib";
import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

// In development the engine serves the API, and Vite serves the app. In production the engine serves both.
const engine = process.env.SEPIA_ENGINE ?? "http://127.0.0.1:8787";

/** Leaves each script and stylesheet beside itself compressed, for the server to send as it is. */
const packed = (): Plugin => ({
  name: "sepia-packed",
  apply: "build",
  writeBundle({ dir = "dist" }) {
    const assets = join(dir, "assets");
    for (const file of readdirSync(assets).filter((name) => /\.(js|css)$/.test(name))) {
      const bytes = readFileSync(join(assets, file));
      if (bytes.length < 1400) continue;
      writeFileSync(join(assets, `${file}.br`), brotliCompressSync(bytes));
      writeFileSync(join(assets, `${file}.gz`), gzipSync(bytes));
    }
  },
});

/** Has the page ask at once for what it always needs, its three weights of type and who's signed in, rather than only once
 * its scripts have run. */
const early = (): Plugin => ({
  name: "sepia-early",
  apply: "build",
  transformIndexHtml: {
    order: "post",
    handler: (_, { bundle }) => [
      { tag: "link", attrs: { rel: "preload", href: "/api/me", as: "fetch", crossorigin: true } },
      ...Object.keys(bundle ?? {})
        .filter((name) => /figtree-latin-[456]00-normal.*\.woff2$/.test(name))
        .map((name) => ({ tag: "link", attrs: { rel: "preload", href: `/${name}`, as: "font", type: "font/woff2", crossorigin: true } })),
    ],
  },
});

export default defineConfig({
  plugins: [react(), early(), packed()],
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
