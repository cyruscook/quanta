import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { chromium } from 'playwright';

const [url, directory] = process.argv.slice(2);
if (!url || !directory) throw new Error('Usage: node performance.mjs VIEWER_URL PROJECT_DIRECTORY');

const project = resolve(directory);
const viewport = { width: 1440, height: 900 };
const executablePath = process.env.QUANTA_CHROME_EXECUTABLE;
const browser = await chromium.launch(executablePath ? { executablePath } : { channel: 'chrome' });
try {
  const page = await browser.newPage({ viewport });
  const cdp = await browser.newBrowserCDPSession();
  let peakPssKiB = 0;
  let samples = 0;
  let sampledAll = true;

  // Sample all reported browser processes. Linux PSS apportions shared physical pages.
  async function sampleMemory() {
    const { processInfo } = await cdp.send('SystemInfo.getProcessInfo');
    let totalKiB = 0;
    for (const { id } of processInfo) {
      try {
        const memory = await readFile(`/proc/${id}/smaps_rollup`, 'utf8');
        totalKiB += Number(/^Pss:\s+(\d+)/m.exec(memory)[1]);
      } catch (error) {
        if (error.code !== 'ENOENT') sampledAll = false;
      }
    }
    peakPssKiB = Math.max(peakPssKiB, totalKiB);
    samples++;
  }

  await page.addInitScript(() => {
    window.receivedFrames = [];
    window.Worker = class extends window.Worker {
      constructor(...args) {
        super(...args);
        this.addEventListener('message', ({ data }) => {
          if (data.result?.timings) {
            const { receipt, width, height, timings } = data.result;
            window.receivedFrames.push({
              revision: receipt.frame.revision, width, height, ...timings,
              sinceOpenMs: performance.now() - window.reviewStarted,
            });
          }
        });
      }
    };
  });

  const requests = [];
  page.on('request', req => requests.push({
    method: req.method(), url: req.url(), body: req.postData() !== null,
  }));
  await page.goto(url);
  await page.waitForFunction(() => !document.querySelector('#version-welcome').textContent.includes('Development')
    && document.querySelector('#version-welcome').textContent.trim().length > 0);
  let sampling;
  const timer = setInterval(() => {
    if (!sampling && process.platform === 'linux') {
      sampling = sampleMemory().catch(() => { sampledAll = false; }).finally(() => { sampling = null; });
    }
  }, 300);
  try {
    await page.evaluate(() => { window.reviewStarted = performance.now(); });
    await page.locator('#snapshot-input').setInputFiles(project);
    await page.waitForFunction(() => {
      const frames = window.receivedFrames.filter(frame => Math.max(frame.width, frame.height) > 300);
      return new Set(frames.map(frame => frame.revision)).size >= 2;
    }, null, { timeout: 120_000 });

    const result = await page.evaluate(async () => {
      const switchMs = [];
      for (let i = 0; i < 12; i++) {
        const side = i % 2 === 0 ? 'a' : 'b';
        const start = performance.now();
        document.querySelector('#view-' + side).click();
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        const displayed = document.querySelector('#photo canvas[data-preview]').dataset.revision;
        if (displayed !== document.querySelector('#id-' + side).title) throw Error('A/B showed the wrong revision');
        switchMs.push(performance.now() - start);
      }
      return { frames: window.receivedFrames, switchMs };
    });
    const assets = new Set(['', 'index.html', 'app.js', 'worker.js', 'review.js', 'review-link.js', 'storage.js',
      'remove-author.js', 'render-client.js', 'styles.css', 'version.json', 'wasm/quanta_wasm.js', 'wasm/quanta_wasm_bg.wasm']);
    for (const request of requests) {
      if (request.url.startsWith('data:')) continue;
      assert.equal(request.method, 'GET');
      assert.equal(request.body, false);
      assert.ok(request.url.startsWith(url) && assets.has(request.url.slice(url.length)), request.url);
    }
    console.log(JSON.stringify({
      browser: browser.version(), viewport, project, url, peakPssKiB, samples, sampledAll,
      release: await page.locator('#version').textContent(), ...result,
    }, null, 2));
  } finally {
    clearInterval(timer);
    await sampling;
  }
} finally {
  await browser.close();
}
