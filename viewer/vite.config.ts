import { readdir, readFile, writeFile } from "node:fs/promises";
import { relative, resolve, sep } from "node:path";
import solid from "vite-plugin-solid";
import { defineConfig, type Plugin } from "vite-plus";

function offlineShell(): Plugin {
  return {
    name: "quanta-offline-shell",
    apply: "build",
    async writeBundle({ dir }) {
      if (!dir) return;
      const entries = await readdir(dir, { recursive: true, withFileTypes: true });
      const files = entries
        .filter((entry) => entry.isFile())
        .map((entry) => relative(dir, resolve(entry.parentPath, entry.name)).split(sep).join("/"));
      // Runtime binaries are verified separately against their pinned digests in the worker.
      const shell = files
        .filter((file) => file !== "offline.js" && !file.startsWith("models/ort"))
        .sort();
      const paths = ["./", "./docs/", "./viewer/", ...shell.map((file) => `./${file}`)];
      const script = await readFile(resolve(import.meta.dirname, "offline.js"), "utf8");
      await writeFile(
        resolve(dir, "offline.js"),
        `const shellFiles = ${JSON.stringify(paths)};\n${script}`,
      );
    },
  };
}

export default defineConfig(({ command }) => ({
  base: command === "serve" ? "/quanta/" : "./",
  publicDir: process.env.QUANTA_VIEWER_PUBLIC ?? "../target/viewer-public",
  plugins: [solid(), offlineShell()],
  fmt: { ignorePatterns: ["mcp/generated/**"] },
  lint: {
    ignorePatterns: ["mcp/generated/**"],
    options: { typeAware: true, typeCheck: true },
  },
  appType: "mpa",
  build: {
    outDir: "../dist/viewer",
    rolldownOptions: {
      input: {
        home: resolve(import.meta.dirname, "index.html"),
        docs: resolve(import.meta.dirname, "docs/index.html"),
        viewer: resolve(import.meta.dirname, "viewer/index.html"),
        // Browser qualification imports the production render client by URL.
        "render-client": resolve(import.meta.dirname, "render-client.js"),
      },
      preserveEntrySignatures: "strict",
      output: {
        entryFileNames: ({ name }) =>
          name === "render-client" ? "render-client.js" : "assets/[name]-[hash].js",
      },
    },
  },
  worker: {
    format: "es",
    rolldownOptions: {
      // Resolve the unbundled wasm-bindgen and model modules relative to the site root.
      output: { entryFileNames: "[name]-[hash].js", chunkFileNames: "[name]-[hash].js" },
    },
  },
}));
