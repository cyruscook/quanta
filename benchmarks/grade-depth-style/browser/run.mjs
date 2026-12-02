import assert from "node:assert/strict";
import {createServer} from "node:http";
import {createReadStream} from "node:fs";
import {mkdir, readFile} from "node:fs/promises";
import {dirname, join, resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {chromium} from "playwright-core";

const here = dirname(fileURLToPath(import.meta.url));
const modules = join(here, "node_modules");
assert(process.argv[2], "Pass the generated fixture directory");
const directory = resolve(process.argv[2]);
const selected = process.argv[3] ?? "all";
const executablePath = process.env.CHROMIUM_BIN ?? "/usr/bin/chromium";
const gates = JSON.parse(await readFile(join(here, "../gates.json"), "utf8"));
const packs = {
    grade: "quanta-adaptive-grade",
    depth: "quanta-midas-v21-small",
    "depth-anything": "quanta-depth-anything-v2-small-uint8",
    style: "quanta-magenta-style",
    "style-onnx": "quanta-magenta-style-onnx",
};
assert(selected === "all" || Object.hasOwn(packs, selected), "Unknown probe feature");
const wanted = selected === "all" ? ["grade", "depth", "style"] : [selected];
const manifests = await Promise.all(wanted.map(async feature => {
    const path = join(here, "../../../packaging/model-packs", packs[feature], "manifest.json");
    return JSON.parse(await readFile(path, "utf8"));
}));
const assets = Object.fromEntries(manifests.flatMap(pack => pack.assets.map(asset => [asset.name, asset])));

function mimeType(path) {
    if (path.endsWith(".js") || path.endsWith(".mjs")) return "text/javascript";
    if (path.endsWith(".wasm")) return "application/wasm";
    return "application/octet-stream";
}

const scripts = [
    "/ort/ort.wasm.min.js",
    "/tf-core/tf-core.min.js",
    "/tf-cpu/tf-backend-cpu.min.js",
    "/tf-lite/tf-tflite.min.js",
    "/probe.js",
];
const server = createServer((request, response) => {
    const url = new URL(request.url, "http://localhost");
    if (url.pathname === "/") {
        response.writeHead(200, {"Content-Type": "text/html"});
        response.end(`<!doctype html><meta charset="utf-8">${scripts.map(src => '<script src="' + src + '"></script>').join("")}`);
        return;
    }
    const routes = [
        ["/ort/", join(modules, "onnxruntime-web/dist")],
        ["/tf-core/", join(modules, "@tensorflow/tfjs-core/dist")],
        ["/tf-cpu/", join(modules, "@tensorflow/tfjs-backend-cpu/dist")],
        ["/tf-lite/", join(modules, "@tensorflow/tfjs-tflite/dist")],
        ["/tf-wasm/", join(modules, "@tensorflow/tfjs-tflite/wasm")],
        ["/pack/", directory],
    ];
    const match = routes.find(([prefix]) => url.pathname.startsWith(prefix));
    const leaf = match && url.pathname.slice(match[0].length);
    const path = url.pathname === "/probe.js" ? join(here, "probe.js") :
        leaf && /^[a-zA-Z0-9._-]+$/.test(leaf) && !leaf.startsWith(".") ? join(match[1], leaf) : null;
    if (!path) {
        response.writeHead(404).end();
        return;
    }
    createReadStream(path)
        .on("error", () => response.writeHead(404).end())
        .on("open", function () {
            response.writeHead(200, {"Content-Type": mimeType(path)});
            this.pipe(response);
        });
});
await mkdir(directory, {recursive: true});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const url = `http://127.0.0.1:${server.address().port}`;

let browser;
try {
    browser = await chromium.launch({
        executablePath,
        args: ["--no-sandbox", "--disable-gpu"],
    });
    const context = await browser.newContext();
    const outbound = [];
    await context.route("**/*", route => {
        const destination = route.request().url();
        if (destination.startsWith(url + "/")) return route.continue();
        outbound.push(destination);
        return route.abort();
    });
    const page = await context.newPage();
    page.on("pageerror", error => console.error(error.toString()));
    await page.goto(url);
    const load = await page.evaluate(async ({selected, assets}) => window.loadModels(selected, assets), {selected, assets});
    // Installed pack inference must operate entirely on the loaded local bytes.
    const requestsDuringInference = [];
    page.on("request", request => requestsDuringInference.push(request.url()));
    await context.setOffline(true);
    const results = await page.evaluate(async thresholds => window.runModels(thresholds), gates);
    console.log(JSON.stringify({
        chromium: browser.version(),
        threads: 1,
        crossOriginIsolated: await page.evaluate(() => crossOriginIsolated),
        load, results, outbound, requestsDuringInference,
    }, null, 2));
    assert.deepEqual(outbound, []);
    assert.deepEqual(requestsDuringInference, []);
    for (const [name, data] of Object.entries(results)) {
        assert(data.pass, `${name} exceeded the frozen numerical tolerance`);
    }
} finally {
    if (browser) await browser.close();
    server.closeAllConnections();
    server.close();
}
