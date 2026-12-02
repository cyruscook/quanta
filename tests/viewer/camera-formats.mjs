import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { access, mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { availableParallelism, cpus, tmpdir } from 'node:os';
import { basename, extname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium, firefox } from 'playwright';
import { cli, digest } from './projects.mjs';

const [viewerDirectory, cliPath] = process.argv.slice(2);
assert.ok(viewerDirectory && cliPath, 'Pass the packaged viewer directory and the native CLI');
const site = resolve(viewerDirectory);
const binary = resolve(cliPath);
const build = JSON.parse(await readFile(join(site, 'version.json')));
if (process.env.GITHUB_SHA) assert.equal(build.commit, process.env.GITHUB_SHA);
const host = { platform: process.platform, arch: process.arch, cpu: cpus()[0]?.model,
  availableParallelism: availableParallelism() };
const repository = fileURLToPath(new URL('../../', import.meta.url));
const fixtures = join(repository, 'tests/fixtures');
const raw = JSON.parse(await readFile(join(fixtures, 'raw/manifest.json')));
const tiff = JSON.parse(await readFile(join(fixtures, 'linear-tiff/cases.json')));
const requested = process.env.QUANTA_BROWSER_CAMERA_FILES?.split(',');
const sources = [
  ...raw.cases.filter(item => !item.cache_only).map(item => ({
    ...item, source: join(fixtures, 'raw', item.file),
  })),
  ...tiff.cases.map(item => ({
    ...item, source: join(fixtures, 'linear-tiff', item.file),
    interpretation: tiff.request.interpretation,
  })),
];
const cache = process.env.QUANTA_RAW_CACHE;
if (cache) {
  for (const item of raw.cases.filter(item => item.cache_only && item.expected && /\.(cr2|dng|raf)$/iu.test(item.file))) {
    const source = join(resolve(cache), item.file);
    try {
      await access(source);
      sources.push({ ...item, source });
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
    }
  }
}
const cases = requested ? sources.filter(({ file }) => requested.includes(file)) : sources;
if (requested) assert.deepEqual(cases.map(({ file }) => file).sort(), [...requested].sort());

const types = {
  '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript',
  '.json': 'application/json', '.wasm': 'application/wasm',
};
const server = createServer(async (request, response) => {
  const path = new URL(request.url, 'http://127.0.0.1').pathname;
  const name = /^\/quanta\/(|[\w.-]+|wasm\/[\w.-]+)$/u.exec(path)?.[1];
  if (request.method !== 'GET' || name === undefined) return response.writeHead(404).end();
  try {
    const file = join(site, name || 'index.html');
    const bytes = await readFile(file);
    response.writeHead(200, { 'Content-Type': types[extname(file)] }).end(bytes);
  } catch {
    response.writeHead(404).end();
  }
}).listen(0, '127.0.0.1');
await once(server, 'listening');

const url = `http://127.0.0.1:${server.address().port}/quanta/`;
const temporary = await mkdtemp(join(tmpdir(), 'quanta-browser-camera-'));
const engines = (process.env.QUANTA_BROWSER_CAMERA_ENGINES ?? 'chromium').split(',');
const report = [];
const failures = [];

function applyInput(document, base_revision) {
  return {
    document, base_revision,
    edits: [{ action: 'insert', node: { id: 'camera-exposure', type: 'exposure', version: 1, params: { ev: 0.35 } } }],
  };
}

async function requestEnvelope(page, command, request) {
  const result = await page.evaluate(({ command, request }) => new Promise((finish, reject) => {
    const port = window.quanta.connect();
    const timer = setTimeout(() => {
      port.close();
      reject(new Error(`Browser ${command} timed out`));
    }, command === 'export' ? 250_000 : 120_000);
    port.onmessage = ({ data }) => {
      if (data.type === 'progress') return;
      clearTimeout(timer);
      port.postMessage({ type: 'close', id: 'close' });
      port.close();
      if (data.files?.image) window.cameraImage = data.files.image;
      if (data.files?.project) window.cameraProject = data.files.project;
      finish({ type: data.type, result: data.result, error: data.error });
    };
    const files = command === 'open' ? { source: document.querySelector('#camera-test-source').files[0] } : {};
    port.postMessage({ version: 3, id: 'camera', command, request, files });
  }), { command, request });
  return result;
}

async function run(page, command, request) {
  const reply = await requestEnvelope(page, command, request);
  assert.equal(reply.type, 'result', `Browser ${command}: ${JSON.stringify(reply.error)}`);
  return reply.result;
}

try {
  for (const engine of engines) {
    assert.ok(['chromium', 'chrome', 'firefox'].includes(engine), `Unsupported camera test engine: ${engine}`);
    const executablePath = process.env.QUANTA_CHROMIUM_EXECUTABLE;
    const browser = engine === 'firefox' ? await firefox.launch()
      : await chromium.launch(executablePath ? { executablePath }
        : engine === 'chrome' ? { channel: 'chrome' } : undefined);
    try {
      for (const item of cases) {
        const { file, source, interpretation, expected } = item;
        assert.equal(digest(await readFile(source)), item.sha256, file);
        const { size: sourceBytes } = await stat(source);
        const directory = join(temporary, engine, file);
        await mkdir(directory, { recursive: true });
        const nativeDocument = join(directory, 'native.quanta');
        const options = interpretation ? { interpretation } : {};
        const context = await browser.newContext();
        let page;
        try {
          page = await context.newPage();
          await page.addInitScript(() => {
            window.cameraWorkerSamples = [];
            window.Worker = class extends window.Worker {
              #pending = new Map();

              constructor(...args) {
                super(...args);
                this.addEventListener('message', ({ data }) => {
                  const pending = this.#pending.get(data.id);
                  this.#pending.delete(data.id);
                  if (!pending) return;
                  const { type, start } = pending;
                  const result = data.result;
                  if (result?.timings || result?.wasmMemoryBytes || data.error) {
                    window.cameraWorkerSamples.push({
                      type, wallMs: performance.now() - start,
                      ...(result?.timings ?? {}),
                      wasmMemoryBytes: result?.wasmMemoryBytes ?? result?.timings?.wasmMemoryBytes,
                      error: data.error?.code,
                    });
                  }
                });
              }

              postMessage(message, ...args) {
                this.#pending.set(message.id, { type: message.type, start: performance.now() });
                return super.postMessage(message, ...args);
              }
            };
          });
          await page.goto(url);
          await page.waitForFunction(() => window.quanta?.connect);
          await page.evaluate(() => {
            const input = document.createElement('input');
            input.id = 'camera-test-source';
            input.type = 'file';
            input.hidden = true;
            document.body.append(input);
          });
          await page.locator('#camera-test-source').setInputFiles(source);
          const request = { document: file, source: basename(source), ...options };
          const rawPixels = expected?.dimensions?.reduce((area, edge) => area * edge, 1);
          const [left, top, right, bottom] = expected?.active_area ?? [0, 0, 0, 0];
          const activePixels = (right - left) * (bottom - top);
          if (rawPixels > 25_000_000 || activePixels > 24_000_000) {
            const denied = await requestEnvelope(page, 'open', request);
            assert.equal(denied.type, 'error', file);
            assert.equal(denied.error.code, 'unsupported_dimensions', file);
            assert.equal(await page.evaluate(() => window.quanta.project()), null, file);
            const result = { build, host, engine, browserVersion: browser.version(), file, sourceBytes,
              outcome: 'rejected at the camera pixel limit', rawPixels, activePixels };
            report.push(result);
            console.log(JSON.stringify(result));
            continue;
          }

          const importStarted = performance.now();
          const opened = await run(page, 'open', request);
          const importMs = performance.now() - importStarted;
          const native = cli(binary, 'open', { document: nativeDocument, source, ...options });
          assert.deepEqual(opened.source, native.source, file);
          assert.equal(opened.head, native.head, file);
          if (expected) assert.equal(opened.source.metadata.raw.mode, expected.mode, file);

          // The editor also develops a fit preview as soon as it opens a project.
          // Let that render finish before timing an agent request.
          const fitStarted = performance.now();
          await page.locator(`#photo canvas[data-revision="${opened.head}"]`).waitFor({ timeout: 120_000 });
          const fitMs = performance.now() - fitStarted;
          const settings = { long_edge: 320, targets: ['receipt'] };
          const renderStarted = performance.now();
          const frame = await run(page, 'render', { document: opened.document, revision: opened.head, ...settings });
          const previewMs = performance.now() - renderStarted;
          assert.equal(frame.frame.width > 0 && frame.frame.height > 0, true, file);
          const nativeFrame = cli(binary, 'render', { document: nativeDocument, revision: native.head, ...settings });
          assert.deepEqual(frame.frame, nativeFrame.frame, file);
          assert.equal(frame.pixel_digest, nativeFrame.pixel_digest, file);
          const candidate = await run(page, 'apply', applyInput(opened.document, opened.head));
          const nativeCandidate = cli(binary, 'apply', applyInput(nativeDocument, native.head));
          assert.equal(candidate.revision.id, nativeCandidate.revision.id, file);
          await run(page, 'save', { document: opened.document, revision: candidate.revision.id, expected_head: opened.head });

          const format = activePixels > 20_000_000 ? 'png' : 'tiff';
          const encoding = { format, bit_depth: format === 'png' ? 8 : 16 };
          const exportStarted = performance.now();
          const browserOutput = await run(page, 'export', {
            document: opened.document, revision: candidate.revision.id,
            destination: `developed.${format}`, ...encoding,
          });
          const exportMs = performance.now() - exportStarted;
          const nativeOutputPath = join(directory, `native.${format}`);
          const nativeOutput = cli(binary, 'export', {
            document: nativeDocument, revision: nativeCandidate.revision.id,
            destination: nativeOutputPath, ...encoding,
          });
          assert.deepEqual([browserOutput.width, browserOutput.height], [nativeOutput.width, nativeOutput.height], file);
          assert.equal(browserOutput.digest, nativeOutput.digest, file);

          if (!item.cache_only) {
            const saved = await run(page, 'backup', { document: opened.document, destination: 'portable.quanta' });
            assert.equal(saved.head, candidate.revision.id, file);
            const zipPath = join(directory, 'project.zip');
            const zip = await page.evaluate(async () => Array.from(new Uint8Array(await window.cameraProject.arrayBuffer())));
            await writeFile(zipPath, Buffer.from(zip));
            const exported = execFileSync('unzip', ['-Z1', zipPath], { encoding: 'utf8' }).split('\n');
            const root = exported.find(name => name.endsWith('/manifest.json'));
            assert.ok(root, 'The portable archive has no project root');
            execFileSync('unzip', ['-q', zipPath, '-d', directory]);
            const document = join(directory, root.slice(0, -'/manifest.json'.length));
            assert.equal(cli(binary, 'open', { document }).head, candidate.revision.id, file);
            const replay = cli(binary, 'export', {
              document, revision: candidate.revision.id, destination: join(directory, `replayed.${format}`),
              ...encoding,
            });
            assert.equal(replay.digest, browserOutput.digest, file);
          }
          const result = { build, host, engine, browserVersion: browser.version(), file, sourceBytes, source: opened.source.identity.digest,
            revision: candidate.revision.id, frame: frame.frame.id, pixels: frame.pixel_digest,
            width: browserOutput.width, height: browserOutput.height, digest: browserOutput.digest, ...encoding,
            timingsMs: { importMs, fitMs, previewMs, exportMs },
            workerSamples: await page.evaluate(() => window.cameraWorkerSamples) };
          report.push(result);
          console.log(JSON.stringify(result));
        } catch (error) {
          failures.push(error);
          const diagnostics = await page?.evaluate(() => ({
            workerSamples: window.cameraWorkerSamples,
            previewStatus: document.querySelector('#preview-status')?.textContent,
            previewMessage: document.querySelector('#preview-message')?.textContent,
          })).catch(() => undefined);
          const result = { build, host, engine, browserVersion: browser.version(), file, sourceBytes,
            outcome: 'failed', error: error.message, ...diagnostics };
          report.push(result);
          console.error(JSON.stringify(result));
        } finally {
          await context.close();
        }
      }
    } finally {
      await browser.close();
    }
  }
  if (process.env.QUANTA_BROWSER_CAMERA_REPORT) {
    await writeFile(resolve(process.env.QUANTA_BROWSER_CAMERA_REPORT), JSON.stringify(report, null, 2) + '\n');
  }
  if (failures.length) throw new AggregateError(failures, 'Camera interoperability checks failed');
} finally {
  await new Promise(finish => server.close(finish));
  await rm(temporary, { recursive: true, force: true });
}
