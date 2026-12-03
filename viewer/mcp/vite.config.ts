import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import solid from "vite-plugin-solid";
import { defineConfig } from "vite-plus";

const require = createRequire(import.meta.url);
const solidLicense = readFileSync(
  resolve(require.resolve("solid-js/package.json"), "../LICENSE"),
  "utf8",
);

// MCP hosts load an isolated HTML resource, so every runtime import is bundled.
export default defineConfig({
  plugins: [solid()],
  publicDir: false,
  build: {
    outDir: "../target/mcp-app",
    emptyOutDir: true,
    rolldownOptions: { output: { banner: `/*! ${solidLicense.trim()} */` } },
    lib: {
      entry: resolve(import.meta.dirname, "main.tsx"),
      formats: ["es"],
      fileName: () => "review-app.js",
    },
  },
});
