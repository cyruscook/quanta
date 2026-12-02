import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { lstat, mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { performance } from 'node:perf_hooks';
import { promisify } from 'node:util';
import { chromium, firefox, webkit } from 'playwright';
import { serveViewer } from './local-browser.mjs';
import { cli, fingerprintTree, objectPath, readProject, snapshot, stageProject } from './projects.mjs';
import { checkSiteRequest } from './site-traffic.mjs';

const repository = fileURLToPath(new URL('../../', import.meta.url));
const site = resolve(process.argv[2]);
const binary = resolve(process.argv[3]);
const output = resolve(process.env.QUANTA_VIEWER_TEST_OUTPUT ?? 'target/qualification/viewer');
const browserNames = (process.env.QUANTA_VIEWER_BROWSERS ?? 'chromium,firefox,webkit').split(',');
const pickerCommand = process.env.QUANTA_VIEWER_OPEN_PICKER;
const run = promisify(execFile);
const timeout = 30_000;
const fullImageTimeout = 120_000;
const viewport = { width: 1360, height: 870 };
const mainCanvas = '#photo canvas[data-preview]';

async function matches(page, selector, expectation) {
  await page.waitForFunction(({ selector, expectation }) => {
    const element = document.querySelector(selector);
    return element && new RegExp(expectation, 'i').test(element.textContent);
  }, { selector, expectation: expectation instanceof RegExp ? expectation.source : expectation }, { polling: 100 });
}

async function frame(page, revision, { fallback = false } = {}) {
  await page.locator(`${mainCanvas}[data-revision="${revision}"]`).waitFor();
  if (fallback) await matches(page, '#preview-status', 'Native preview');
  const status = await page.locator('#preview-status').textContent();
  assert.ok(status.includes(revision.slice(0, 7)), `Preview identified unexpected revision: ${status}`);
  return status;
}

async function revisionButton(page, revision) {
  await openHistory(page);
  const button = page.locator(`#revision-list [data-revision="${revision}"] .revision-select`);
  await button.waitFor();
  return button;
}

async function openHistory(page) {
  if (!await page.locator('#history').isVisible()) await page.locator('#toggle-history').click();
}

async function choose(page, revision) {
  await (await revisionButton(page, revision)).click();
  await frame(page, revision);
}

async function canvasData(page) {
  return page.locator(mainCanvas).evaluate(async canvas => {
    const context = canvas.getContext('2d', { colorSpace: 'srgb' });
    const pixels = context.getImageData(0, 0, canvas.width, canvas.height).data;
    const hash = await crypto.subtle.digest('SHA-256', pixels);
    const digest = [...new Uint8Array(hash)].map(byte => byte.toString(16).padStart(2, '0')).join('');
    return {
      digest, width: canvas.width, height: canvas.height,
      colorSpace: context.getContextAttributes?.().colorSpace,
    };
  });
}

async function nativeCanvasParity(page, project, revision, options = {}) {
  const actual = await canvasData(page);
  const native = await project.reference(revision, { width: actual.width, height: actual.height, ...options });
  assert.equal(native.frame.width, actual.width);
  assert.equal(native.frame.height, actual.height);
  if (actual.colorSpace !== undefined) assert.equal(actual.colorSpace, 'srgb');
  const png = (await readFile(native.preview.path)).toString('base64');
  const metrics = await page.locator(mainCanvas).evaluate(async (canvas, png) => {
    const native = new Image();
    native.src = 'data:image/png;base64,' + png;
    await native.decode();
    const reference = document.createElement('canvas');
    reference.width = native.width;
    reference.height = native.height;
    const context = reference.getContext('2d', { colorSpace: 'srgb' });
    context.drawImage(native, 0, 0);
    const expected = context.getImageData(0, 0, native.width, native.height).data;
    const observed = canvas.getContext('2d', { colorSpace: 'srgb' }).getImageData(0, 0, canvas.width, canvas.height).data;
    let maxError = 0;
    let changedSamples = 0;
    for (let index = 0; index < expected.length; index++) {
      const error = Math.abs(expected[index] - observed[index]);
      maxError = Math.max(maxError, error);
      if (error) changedSamples++;
    }
    return { maxError, changedSamples, samples: expected.length };
  }, png);
  assert.equal(metrics.maxError, 0, `Native sRGB8 preview and displayed canvas diverged: ${JSON.stringify(metrics)}`);
  return { ...metrics, width: actual.width, height: actual.height, nativeFloatDigest: native.pixel_digest };
}

async function settledFit(page) {
  await page.waitForFunction(selector => {
    const canvas = document.querySelector(selector);
    const box = document.querySelector('#photo-inner');
    if (!canvas || !box) return false;
    const width = Math.max(box.clientWidth, box.clientHeight);
    const density = Math.min(2, window.devicePixelRatio || 1);
    const edge = Math.max(192, Math.min(1984, Math.ceil(width * density / 64) * 64));
    return Math.max(canvas.width, canvas.height) >= edge;
  }, mainCanvas, { polling: 100 });
}

async function bounds(page) {
  const photograph = await page.locator(mainCanvas).boundingBox();
  const area = await page.locator('#viewport').boundingBox();
  assert.ok(photograph && area);
  const { x, y, width, height } = photograph;
  assert.ok(x >= area.x && y >= area.y && x + width <= area.x + area.width + 0.5 &&
    y + height <= area.y + area.height + 0.5, 'The whole image should fit inside the viewport');
  return photograph;
}

async function pickSnapshot(page, path) {
  const selected = page.waitForEvent('filechooser');
  await page.locator('#welcome-import:visible, #refresh:visible').click();
  await (await selected).setFiles(path);
}

async function importSnapshot(page, path) {
  await pickSnapshot(page, path);
  await matches(page, '#project-mode', 'Snapshot');
}

async function watch(context, siteUrl, { wasm = true } = {}) {
  const requests = [];
  const errors = [];
  context.on('request', request => requests.push({
    url: request.url(), method: request.method(), hasBody: request.postDataBuffer() !== null,
  }));
  context.on('response', response => {
    if (response.status() >= 400) errors.push(`${response.status()} ${response.url()}`);
  });
  context.on('page', page => page.on('pageerror', error => errors.push(error.message)));
  return () => {
    for (const request of requests) checkSiteRequest(request, siteUrl);
    assert.deepEqual(errors, []);
    if (wasm) assert.ok(requests.some(request => request.url.endsWith('.wasm')), 'The static WASM asset must load');
    return requests.length;
  };
}

async function browserContext(browser, url) {
  const context = await browser.newContext({ viewport });
  context.setDefaultTimeout(timeout);
  return { context, verifyTraffic: await watch(context, new URL('../', url)) };
}

async function pagesRoutes(browser, siteUrl, viewerUrl, build) {
  const context = await browser.newContext({ viewport });
  context.setDefaultTimeout(timeout);
  const verifyTraffic = await watch(context, siteUrl, { wasm: false });
  try {
    const page = await context.newPage();
    const readClipboard = await clipboard(page, context, browser.browserType().name() === 'chromium', siteUrl);
    const docsUrl = new URL('docs/', siteUrl).href;
    assert.equal((await page.goto(siteUrl)).status(), 200);
    await page.getByRole('heading', { level: 1, name: /photo editing for agents/i }).waitFor();
    const comparison = page.getByRole('slider', { name: 'Before and after comparison' });
    assert.equal(await comparison.inputValue(), '50');
    await comparison.press('ArrowRight');
    assert.equal(await comparison.getAttribute('aria-valuetext'), '51 percent original, 49 percent edited');
    for (const [name, position] of [['Original', '100'], ['Edited', '0'], ['Split view', '50']]) {
      const view = page.getByRole('button', { name, exact: true });
      await view.click();
      assert.equal(await comparison.inputValue(), position);
      assert.equal(await view.getAttribute('aria-pressed'), 'true');
    }
    assert.equal((await page.goto(docsUrl)).status(), 200);
    await page.getByRole('heading', { level: 1, name: 'Using Quanta' }).waitFor();
    assert.equal((await page.goto(viewerUrl)).status(), 200);
    await page.locator('#welcome-import').waitFor();
    await page.waitForFunction(version => document.querySelector('#version-welcome')?.textContent.includes(version), build.version);
    await page.goBack();
    await page.locator('header').getByRole('link', { name: 'Quanta', exact: true }).click();
    await page.waitForURL(siteUrl);
    await page.locator('header').getByRole('link', { name: 'Viewer', exact: true }).click();
    await page.waitForURL(viewerUrl);
    await page.goBack();
    await page.locator('header').getByRole('link', { name: 'Docs', exact: true }).click();
    await page.waitForURL(docsUrl);
    const copy = page.getByRole('button', { name: 'Copy installation command' });
    await copy.click();
    await copy.filter({ hasText: /^Copied$/ }).waitFor();
    assert.equal(await readClipboard(), 'brew install cyruscook/tap/quanta');
    await page.locator('header').getByRole('link', { name: 'Viewer', exact: true }).click();
    await page.waitForURL(viewerUrl);
    await page.locator('header').getByRole('link', { name: /quanta viewer/i }).click();
    await page.waitForURL(siteUrl);
    return verifyTraffic();
  } finally {
    await context.close();
  }
}

async function keyboardBody(page, key) {
  await page.locator('body').evaluate(body => {
    body.tabIndex = -1;
    body.focus();
  });
  await page.keyboard.press(key);
}

async function review(page, project, screenshot, metrics) {
  await frame(page, project.saved);
  await page.locator('#history').waitFor({ state: 'hidden' });
  await page.locator('#inspector').waitFor({ state: 'hidden' });
  await openHistory(page);
  await page.locator('#toggle-inspector').click();
  assert.equal(await page.locator('#revision-level').getAttribute('aria-pressed'), 'true');
  assert.equal(await page.locator('#rail-parent-id').textContent(), project.base.slice(0, 7));
  await page.locator('#revision-up').click();
  const base = await revisionButton(page, project.base);
  assert.equal(await base.evaluate(button => document.activeElement === button), true);
  await page.keyboard.press('ArrowRight');
  assert.equal(await page.locator('#rail-parent-id').textContent(), project.base.slice(0, 7));
  await frame(page, project.saved);
  await choose(page, project.selected);
  await matches(page, '#id-a', project.base.slice(0, 7));
  await matches(page, '#id-b', project.selected.slice(0, 7));
  await matches(page, '#changes', 'exposure');
  await settledFit(page);
  const selected = await canvasData(page);
  const fit = await bounds(page);
  const neutral = await page.locator('#viewport').evaluate(element => getComputedStyle(element).backgroundColor);
  assert.equal(neutral, 'rgb(119, 119, 119)');

  await keyboardBody(page, 'Space');
  await frame(page, project.base);
  assert.notEqual((await canvasData(page)).digest, selected.digest, 'The native edit must change the image');
  assert.deepEqual(await bounds(page), fit);
  await keyboardBody(page, 'b');
  await frame(page, project.selected);
  assert.equal((await canvasData(page)).digest, selected.digest);

  await page.locator('#compare-saved').click();
  await matches(page, '#id-a', project.saved.slice(0, 7));
  await page.locator('#view-a').click();
  await frame(page, project.saved);
  assert.deepEqual(await bounds(page), fit);
  await page.locator('#view-b').click();
  await frame(page, project.selected);
  assert.equal((await canvasData(page)).digest, selected.digest);

  await page.locator('#surround').selectOption('white');
  assert.equal(await page.locator('#photo').getAttribute('data-alpha'), 'neutral');
  assert.equal((await canvasData(page)).digest, selected.digest);
  await page.locator('#surround').selectOption('neutral');
  await page.locator('#alpha').selectOption('checkerboard');
  assert.equal(await page.locator('#viewport').getAttribute('data-surround'), 'neutral');
  assert.equal((await canvasData(page)).digest, selected.digest);
  const alphaColor = page.locator('#alpha-color');
  assert.ok(await alphaColor.isHidden());
  await page.locator('#alpha').selectOption('custom');
  await alphaColor.fill('#1982ad');
  assert.equal(await page.locator('#photo').evaluate(element => getComputedStyle(element).backgroundColor),
    'rgb(25, 130, 173)');
  assert.equal((await canvasData(page)).digest, selected.digest);
  await page.locator('#alpha').selectOption('neutral');
  assert.ok(await alphaColor.isHidden());
  await verifyDisplayModes(page, project);

  await page.locator('#toggle-inspector').click();
  await page.locator('#inspector').waitFor({ state: 'hidden' });
  await settledFit(page);
  await page.locator('#toggle-inspector').click();
  await keyboardBody(page, 'f');
  await page.locator('#history').waitFor({ state: 'hidden' });
  await page.locator('#inspector').waitFor({ state: 'hidden' });
  await settledFit(page);
  const cleanRender = await canvasData(page);
  await page.keyboard.press('Escape');
  await page.locator('#history').waitFor();
  await page.locator('#inspector').waitFor();
  await frame(page, project.selected);
  assert.deepEqual(await canvasData(page), cleanRender);
  metrics.canvas = await nativeCanvasParity(page, project, project.selected);

  if (project.mask) {
    await page.locator('#show-masks').click();
    await page.locator('#mask-select').selectOption(project.mask);
    const overlay = page.locator('#photo canvas[data-overlay]');
    await overlay.waitFor();
    assert.ok(await overlay.evaluate(canvas =>
      canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data.some((value, index) => index % 4 === 3 && value > 0)));
    assert.equal((await canvasData(page)).digest, cleanRender.digest);
    await page.screenshot({ path: screenshot.replace('.png', '-mask.png') });
    await page.locator('#hide-mask').click();
    await overlay.waitFor({ state: 'hidden' });
    assert.equal((await canvasData(page)).digest, cleanRender.digest);
    const branch = page.locator(`.revision-card[data-revision="${project.selected}"] .revision-descend`);
    assert.match(await branch.getAttribute('aria-label'), /1 descendant$/);
    await branch.click();
    assert.deepEqual(await page.locator('.revision-card').evaluateAll(cards =>
      cards.map(card => card.dataset.revision)), [project.changedGeometry]);
    assert.equal(await page.locator('#rail-parent-id').textContent(), project.selected.slice(0, 7));
    await frame(page, project.selected);
    await page.keyboard.press('Home');
    await frame(page, project.changedGeometry);
    await matches(page, '#geometry-status', 'Different geometry');
    assert.notEqual((await bounds(page)).height / (await bounds(page)).width, fit.height / fit.width);
    await page.keyboard.press('ArrowLeft');
    assert.equal(await page.locator('#rail-parent-id').textContent(), project.base.slice(0, 7));
    const fullTree = page.locator('#all-revisions');
    await fullTree.focus();
    await page.keyboard.press('Enter');
    assert.equal(await fullTree.evaluate(button => document.activeElement === button), true);
    const cropRow = page.locator(`.revision-card[data-revision="${project.changedGeometry}"]`);
    assert.ok(await cropRow.evaluate(card => parseFloat(getComputedStyle(card).marginInlineStart) > 0));
    assert.equal(await cropRow.locator('.revision-parent').textContent(), `Parent ${project.selected.slice(0, 7)}`);
    await cropRow.locator('.revision-select').focus();
    await page.keyboard.press('ArrowLeft');
    await frame(page, project.selected);
    await page.locator('#revision-level').click();
    assert.equal(await cropRow.count(), 0);
    await page.locator('#compare-saved').click();
    await matches(page, '#id-a', project.saved.slice(0, 7));
  }
  await page.screenshot({ path: screenshot });
}

async function verifyDisplayModes(page, project) {
  const original = await canvasData(page);
  const compare = page.locator('#side-by-side');
  const left = page.locator('#comparison-photo-a canvas');
  const right = page.locator('#comparison-photo-b canvas');
  const fullscreen = page.locator('#fullscreen');
  const fullscreenButton = page.locator('#fullscreen-view');

  await page.locator('#compare-parent').click();
  await compare.click();
  await page.locator(`#comparison-photo-a canvas[data-revision="${project.base}"]`).waitFor();
  await page.locator(`#comparison-photo-b canvas[data-revision="${project.selected}"]`).waitFor();
  await matches(page, '#comparison-label-a', `A.*Parent.*${project.base.slice(0, 7)}`);
  await matches(page, '#comparison-label-b', `B.*Selected.*${project.selected.slice(0, 7)}`);
  assert.equal(await compare.getAttribute('aria-pressed'), 'true');
  assert.equal(await page.locator('#view-b').getAttribute('aria-pressed'), 'false');
  const leftBounds = await left.boundingBox();
  const rightBounds = await right.boundingBox();
  assert.ok(leftBounds.x + leftBounds.width <= rightBounds.x, 'A and B should occupy separate panes');
  assert.ok(Math.abs(leftBounds.y - rightBounds.y) <= 1, 'Matching geometry should align vertically');

  if (project.changedGeometry) {
    await page.locator('#all-revisions').click();
    await (await revisionButton(page, project.changedGeometry)).click();
    await matches(page, '#geometry-status', 'Different geometry');
    for (const canvas of [left, right]) {
      const geometry = await canvas.evaluate(element => {
        const bounds = element.getBoundingClientRect();
        return { displayed: bounds.width / bounds.height, native: element.width / element.height };
      });
      assert.ok(Math.abs(geometry.displayed - geometry.native) < 0.001, 'Fit must preserve each render’s aspect ratio');
    }
    await (await revisionButton(page, project.selected)).click();
    await page.locator('#revision-level').click();
  }

  const otherPane = await left.boundingBox();
  await checkZoomAndPan(page, '#comparison-photo-b', '#comparison-area-b', async () => {
    assert.deepEqual(await left.boundingBox(), otherPane, 'Panning B should leave the A pane in place');
    assert.equal(await page.locator('#zoom-level').textContent(), 'Mixed');
  });
  await fullscreenButton.click();
  await fullscreen.locator(`canvas[data-revision="${project.selected}"]`).waitFor();
  if (['chromium', 'firefox'].includes(page.context().browser().browserType().name())) {
    await page.waitForFunction(() => document.fullscreenElement?.id === 'fullscreen-stage');
  }
  await page.waitForFunction(() => {
    const canvas = document.querySelector('#fullscreen-photo canvas');
    const area = document.querySelector('#fullscreen-area');
    const bounds = Math.max(area.clientWidth, area.clientHeight);
    const density = Math.min(2, window.devicePixelRatio || 1);
    const edge = Math.max(192, Math.min(1984, Math.ceil(bounds * density / 64) * 64));
    return canvas && Math.max(canvas.width, canvas.height) === edge;
  });
  await checkZoomAndPan(page, '#fullscreen-photo', '#fullscreen-area');
  const fullscreenPreview = fullscreen.locator('canvas[data-preview]');
  await page.locator('#fullscreen-zoom-in').click();
  await page.locator('#fullscreen-photo').evaluate(image => image.focus({ preventScroll: true }));
  await page.keyboard.press('ArrowUp');
  const zoomedFullscreen = await fullscreenPreview.boundingBox();
  const fullscreenArea = await page.locator('#fullscreen-area').boundingBox();
  const focusY = (fullscreenArea.y + fullscreenArea.height / 2 - zoomedFullscreen.y) / zoomedFullscreen.height;
  await fullscreen.getByRole('button', { name: 'Actual pixels' }).click();
  const actual = fullscreen.locator('#actual-pixel-area img');
  await page.waitForFunction(() => document.querySelector('#actual-pixel-area img')
    || document.querySelector('#actual-pixel-status').textContent.includes('For a native 100% preview'),
    null, { timeout: fullImageTimeout });
  assert.ok(await actual.isVisible(), await fullscreen.locator('#actual-pixel-status').textContent());
  const full = await project.reference(project.selected, {});
  assert.deepEqual(await actual.evaluate(img => [img.naturalWidth, img.naturalHeight, img.clientWidth, img.clientHeight]),
    [full.frame.width, full.frame.height, full.frame.width, full.frame.height]);
  assert.ok(await page.locator('#fullscreen-preview-zoom').isHidden());
  await checkActualPixelPan(page, focusY);
  await fullscreen.getByRole('button', { name: 'Actual pixels' }).click();
  await fullscreenPreview.waitFor();
  assert.deepEqual(await fullscreenPreview.boundingBox(), zoomedFullscreen,
    'Closing Actual pixels should restore the fullscreen preview zoom and pan');
  await fullscreen.getByRole('button', { name: 'Exit fullscreen' }).click();
  await fullscreen.waitFor({ state: 'hidden' });
  await left.waitFor();
  await right.waitFor();

  await page.locator('#view-a').click();
  await frame(page, project.base);
  assert.equal(await compare.getAttribute('aria-pressed'), 'false');
  await page.locator('#fullscreen-stage').evaluate(stage => {
    stage.requestFullscreen = undefined;
  });
  await fullscreenButton.click();
  await fullscreen.locator(`canvas[data-revision="${project.base}"]`).waitFor();
  assert.equal(await page.evaluate(() => document.fullscreenElement), null);
  await page.keyboard.press('Escape');
  await fullscreen.waitFor({ state: 'hidden' });
  await frame(page, project.base);
  assert.equal(await fullscreenButton.evaluate(button => document.activeElement === button), true);
  await page.locator('#fullscreen-stage').evaluate(stage => {
    delete stage.requestFullscreen;
  });
  await page.locator('#view-b').click();
  await frame(page, project.selected);
  assert.deepEqual(await canvasData(page), original, 'Leaving fullscreen restores the ordinary review render');
  await checkZoomAndPan(page, '#photo', '#photo-inner');
  await checkZoomControls(page, project);
  await page.locator('#compare-saved').click();
}

async function clipboard(page, context, chromiumBased, url) {
  if (chromiumBased) {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: url });
    return () => page.evaluate(() => navigator.clipboard.readText());
  }
  await page.addInitScript(() => {
    const save = navigator.clipboard.writeText.bind(navigator.clipboard);
    navigator.clipboard.writeText = async text => {
      await save(text);
      globalThis.copiedRevision = text;
    };
  });
  return () => page.evaluate(() => globalThis.copiedRevision);
}

async function verifyCopy(page, readClipboard, project) {
  await page.locator('#copy-a').click();
  assert.equal(await readClipboard(), project.saved);
  await page.locator('#copy-b').click();
  assert.equal(await readClipboard(), project.selected);
}

async function verifyExport(page, project, encoding, directory, options = {}) {
  const { revision = project.selected, initialDimensions } = options;
  const { format, profile = 'srgb', bit_depth = 8, alpha_handling = 'auto',
    compression = 'auto', metadata = 'color_only', jpeg_quality = 90 } = encoding;
  await page.locator('#show-export').click();
  const selector = page.locator('#export-revision-select');
  assert.equal(await selector.inputValue(), project.selected);
  if (revision !== project.selected) {
    await matches(page, '#export-dimensions', `Full resolution.*${initialDimensions.width} × ${initialDimensions.height} px`);
    await selector.selectOption(revision);
  }
  await page.locator('#export-format').selectOption(format);
  await page.locator('#export-profile').selectOption(profile);
  await page.locator('#export-gamut').selectOption(encoding.gamut_mapping ?? '');
  if (profile !== 'linear_srgb' && format !== 'jpeg') await page.locator('#export-depth').selectOption(String(bit_depth));
  await page.locator('#export-alpha').selectOption(alpha_handling);
  if (format === 'jpeg') await page.locator('#export-quality').fill(String(jpeg_quality));
  else await page.locator('#export-compression').selectOption(compression);
  if (profile === 'display_p3') assert.ok(await page.locator('#export-metadata').isDisabled());
  else await page.locator('#export-metadata').selectOption(metadata);
  const extension = { jpeg: 'jpg', png: 'png', tiff: 'tif' }[format];
  const destination = join(directory, `native-${revision.slice(0, 7)}-${profile}.${extension}`);
  const native = cli(binary, 'export', { document: project.document, revision, destination, ...encoding });
  await matches(page, '#export-dimensions', `Full resolution.*${native.frame.width} × ${native.frame.height} px`);
  const [output] = await Promise.all([
    page.waitForEvent('download', { timeout: fullImageTimeout }),
    page.locator('#download-export').click(),
  ]).catch(async error => {
    const status = await page.locator('#export-status').textContent();
    throw new Error(`Export download failed. ${status}`, { cause: error });
  });
  assert.match(output.suggestedFilename(), new RegExp(`-${revision.slice(0, 7)}\\.${extension}$`));
  await matches(page, '#export-status', `Download started.*${native.frame.width} × ${native.frame.height}`);
  const actual = await readFile(await output.path());
  const expected = await readFile(destination);
  assert.ok(actual.equals(expected), 'Browser and native export bytes diverged for ' + format);
  if (format === 'jpeg' || format === 'png') {
    const dimensions = await page.evaluate(async ({ format, bytes }) => {
      const image = new Image();
      image.src = `data:image/${format};base64,${bytes}`;
      await image.decode();
      return { width: image.naturalWidth, height: image.naturalHeight };
    }, { format, bytes: actual.toString('base64') });
    assert.deepEqual(dimensions, { width: native.frame.width, height: native.frame.height });
    if (format === 'jpeg') {
      const preview = await page.locator(mainCanvas).evaluate(canvas => ({ width: canvas.width, height: canvas.height }));
      assert.ok(preview.width < dimensions.width && preview.height < dimensions.height,
        'The downloaded image must have more pixels than the displayed preview');
    }
  }
  await page.locator('#close-export').click();
  return { format, width: native.frame.width, height: native.frame.height, bytes: actual.length };
}

async function largeExportFlow(browser, url, directory) {
  const { context, verifyTraffic } = await browserContext(browser, url);
  try {
    const page = await context.newPage();
    await page.goto(url);
    const dimensions = { width: 6000, height: 4000 };
    const jpeg = await page.evaluate(({ width, height }) => {
      const canvas = document.createElement('canvas');
      canvas.width = width;
      canvas.height = height;
      const context = canvas.getContext('2d', { colorSpace: 'srgb' });
      const gradient = context.createLinearGradient(0, 0, width, height);
      gradient.addColorStop(0, '#3c7293');
      gradient.addColorStop(0.5, '#98bbb1');
      gradient.addColorStop(1, '#c47657');
      context.fillStyle = gradient;
      context.fillRect(0, 0, width, height);
      return canvas.toDataURL('image/jpeg', 0.85).split(',')[1];
    }, dimensions);
    await mkdir(directory, { recursive: true });
    const source = join(directory, 'gradient.jpg');
    await writeFile(source, jpeg, 'base64');
    const document = join(directory, 'large.quanta');
    const { head } = cli(binary, 'open', { document, source });
    const { revision } = cli(binary, 'apply', { document, base_revision: head, edits: [{
      action: 'insert', node: { id: 'brighten-gradient', type: 'exposure', version: 1, params: { ev: 0.45 } },
    }] });
    cli(binary, 'save', { document, expected_head: head, revision: revision.id });
    await rm(source);
    const project = { document, selected: revision.id };
    await importSnapshot(page, await snapshot(project, join(directory, 'snapshot', basename(document))));
    await frame(page, project.selected);
    const report = await verifyExport(page, project, { format: 'jpeg', jpeg_quality: 83 }, directory);
    assert.equal(report.width, dimensions.width);
    assert.equal(report.height, dimensions.height);
    verifyTraffic();
    return report;
  } finally {
    await context.close();
  }
}

async function verifyRemoveDraft(page, project, revision, nativeFrame) {
  const button = page.locator('#show-remove');
  await button.click();
  await matches(page, '#remove-revision', revision.slice(0, 7));
  const copy = page.locator('#copy-remove');
  const finish = page.locator('#remove-finish');
  const canvas = page.locator('#remove-overlay');
  const tool = page.locator('#remove-tool');
  assert.ok(await copy.isDisabled());
  assert.ok(await finish.isDisabled());
  assert.equal(await page.locator('#remove-grain').inputValue(), '1');
  const size = await page.locator('#remove-image').evaluate(({ width, height }) => ({ width, height }));
  async function plot(points) {
    const { x, y, width, height } = await canvas.boundingBox();
    for (const [u, v] of points) await page.mouse.click(x + u * width, y + v * height);
  }
  await plot([[0.25, 0.25], [0.44, 0.25]]);
  assert.ok(await finish.isDisabled());
  await page.locator('#remove-undo').click();
  await page.setViewportSize({ width: 640, height: 700 });
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await plot([[0.4, 0.25], [0.25, 0.4]]);
  await finish.click();
  assert.ok(await copy.isEnabled());

  await tool.selectOption('sampling');
  await plot([[0.1, 0.1], [0.7, 0.1], [0.7, 0.21], [0.1, 0.21]]);
  await finish.click();
  await plot([[0.1, 0.5], [0.7, 0.5], [0.7, 0.75], [0.1, 0.75]]);
  await finish.click();
  await tool.selectOption('protection');
  await plot([[0.28, 0.28], [0.31, 0.28], [0.28, 0.33]]);
  await finish.click();
  await tool.selectOption('guide');
  await canvas.focus();
  await page.keyboard.press('Space');
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('Space');
  assert.ok(await copy.isDisabled(), 'Copy requires every drawn shape to be finished');
  await finish.click();
  const grain = page.locator('#remove-grain');
  await grain.fill('1.5');
  assert.ok(await copy.isDisabled());
  await grain.fill('0.4');
  await page.evaluate(() => {
    navigator.clipboard.writeText = async () => { throw new Error('Clipboard denied'); };
  });
  await copy.click();
  const request = page.locator('#remove-request');
  await request.waitFor();
  const message = await request.inputValue();
  const commands = message.split('\n\n').filter(step => step.startsWith('quanta ')).map(step => {
    const newline = step.indexOf('\n');
    return { command: step.split(' ')[1], body: JSON.parse(step.slice(newline)) };
  });
  const documentPath = project.document;
  if (!nativeFrame) {
    assert.equal(commands[0].command, 'render');
    assert.equal(commands[0].body.revision, revision);
  }
  const frameId = nativeFrame?.id ?? '<FRAME_ID>';
  assert.deepEqual(commands.map(({ command }) => command), [
    ...(nativeFrame ? [] : ['render']), 'mask', 'mask', 'mask', 'mask', 'mask', 'apply', 'render',
  ]);
  const [target, firstDonor, secondDonor, sampling, protection] = commands.filter(({ command }) => command === 'mask').map(({ body }) => body);
  assert.equal(target.geometry.type, 'polygon');
  assert.equal(target.geometry.points.length, 3);
  for (const [index, [u, v]] of [[0.25, 0.25], [0.4, 0.25], [0.25, 0.4]].entries()) {
    const [x, y] = target.geometry.points[index];
    assert.ok(Math.abs(x - size.width * u) <= size.width / 100);
    assert.ok(Math.abs(y - size.height * v) <= size.height / 100);
  }
  for (const body of [target, firstDonor, secondDonor, sampling, protection]) assert.equal(body.frame, frameId);
  assert.deepEqual(sampling.geometry, {
    type: 'combine', operation: 'union', left: '<DONOR_MASK_ID_PART_1>', right: '<DONOR_MASK_ID_PART_2>',
  });
  const apply = commands.at(-2).body;
  assert.equal(apply.base_revision, revision);
  const { node } = apply.edits[0];
  assert.equal(node.type, 'remove');
  assert.equal(node.version, 1);
  assert.equal(node.mask, '<TARGET_MASK_ID>');
  assert.equal(node.params.frame, frameId);
  assert.equal(node.params.grain, 0.4);
  assert.equal(node.params.sampling_mask, '<DONOR_MASK_ID>');
  assert.equal(node.params.protection_mask, '<PROTECTION_MASK_ID>');
  const [[from, to]] = node.params.guides;
  assert.deepEqual(to, [Number((from[0] + 2).toFixed(3)), from[1]]);

  const scope = page.locator('#remove-region');
  const addRegion = page.locator('#remove-add-region');
  await addRegion.click();
  assert.equal(await scope.inputValue(), '0');
  assert.equal(await tool.inputValue(), 'target');
  assert.ok(await tool.locator('option[value="guide"]').evaluate(option => option.disabled));
  assert.ok(await copy.isDisabled());
  await plot([[0.26, 0.26], [0.35, 0.26], [0.26, 0.34]]);
  await finish.click();
  await scope.selectOption('');
  assert.ok(await copy.isDisabled(), 'Every region needs finished target and donor masks');
  await scope.selectOption('0');
  await tool.selectOption('sampling');
  await plot([[0.4, 0.34], [0.6, 0.34], [0.4, 0.5]]);
  await finish.click();
  assert.ok(await copy.isEnabled());
  await addRegion.click();
  await plot([[0.31, 0.30]]);
  await scope.selectOption('0');
  assert.ok(await copy.isDisabled(), 'An unfinished region in another scope blocks copying');
  await scope.selectOption('1');
  await page.locator('#remove-delete-region').click();
  assert.ok(await copy.isEnabled());
  await copy.click();
  await request.waitFor();
  const guided = (await request.inputValue()).split('\n\n').find(step => step.startsWith('quanta apply '));
  const guidedNode = JSON.parse(guided.slice(guided.indexOf('\n'))).edits[0].node;
  assert.equal(guidedNode.mask, node.mask);
  assert.equal(guidedNode.version, 2);
  assert.deepEqual(guidedNode.params, { ...node.params, donor_regions: [
    { target_mask: '<REGION_1_TARGET_MASK_ID>', sampling_mask: '<REGION_1_DONOR_MASK_ID>' },
  ] });

  await page.keyboard.press('Escape');
  await page.locator('#remove-dialog').waitFor({ state: 'hidden' });
  assert.ok(await button.evaluate(element => element === document.activeElement));
  await button.click();
  assert.ok(await copy.isDisabled(), 'Reopening starts an empty draft');
  assert.ok(await scope.isHidden(), 'Reopening clears donor regions');
  await page.keyboard.press('Escape');
  await page.setViewportSize(viewport);

  const saved = project.hasSaved();
  const receipt = nativeFrame ?? cli(binary, 'render', { ...commands[0].body, document: documentPath }).frame;
  if (!nativeFrame) assert.ok(message.includes(`observed browser frame ${receipt.id}`));
  assert.equal(receipt.width, size.width);
  assert.equal(receipt.height, size.height);
  const createMask = (body) => cli(binary, 'mask', { ...body, document: documentPath, frame: receipt.id }).mask.id;
  node.mask = createMask(target);
  sampling.geometry.left = createMask(firstDonor);
  sampling.geometry.right = createMask(secondDonor);
  node.params.sampling_mask = createMask(sampling);
  node.params.protection_mask = createMask(protection);
  node.params.frame = receipt.id;
  const candidate = cli(binary, 'apply', { ...apply, document: documentPath }).revision;
  assert.equal(candidate.parent, revision);
  assert.equal(project.hasSaved(), saved);
  const inspect = commands.at(-1).body;
  assert.deepEqual(inspect, { document: basename(documentPath), revision: '<CANDIDATE_REVISION_ID>' });
  const result = cli(binary, 'render', { ...inspect, document: documentPath, revision: candidate.id });
  assert.equal(result.frame.revision, candidate.id);
  return candidate.id;
}

async function removeAuthorFlow(browser, url, project, location) {
  const { context, verifyTraffic } = await browserContext(browser, url);
  try {
    const page = await context.newPage();
    await page.goto(url);
    const folder = await snapshot(project, join(location, 'draft', basename(project.document)));
    const before = await fingerprintTree(folder);
    await importSnapshot(page, folder);
    await frame(page, project.saved);
    const candidate = await verifyRemoveDraft(page, project, project.saved);
    assert.deepEqual(await fingerprintTree(folder), before, 'Removal authoring must leave the snapshot unchanged');
    await importSnapshot(page, await snapshot(project, join(location, 'candidate', basename(project.document))));
    await openHistory(page);
    await page.locator('#all-revisions').click();
    await choose(page, candidate);
    verifyTraffic();
  } finally {
    await context.close();
  }
}

async function snapshotFlow(browser, capability, url, project, location, screenshot, metrics) {
  const { context, verifyTraffic } = await browserContext(browser, url);
  try {
    const page = await context.newPage();
    const readClipboard = await clipboard(page, context, capability.live, url);
    await page.goto(url);
    const initial = await snapshot(project, join(location, 'initial', basename(project.document)));
    const before = await fingerprintTree(initial);
    const started = performance.now();
    await importSnapshot(page, initial);
    await frame(page, project.saved);
    metrics.openMs = Math.round(performance.now() - started);
    await review(page, project, screenshot, metrics);
    await verifyCopy(page, readClipboard, project);
    await page.locator('#view-a').click();
    await frame(page, project.saved);
    if (project.mask) {
      const screen = await canvasData(page);
      await page.locator('#print-proof').selectOption('fogra39_coated');
      await frame(page, project.saved);
      assert.notEqual((await canvasData(page)).digest, screen.digest);
      await page.locator('#print-proof').selectOption('');
      await frame(page, project.saved);
      assert.equal((await canvasData(page)).digest, screen.digest);
    }
    const encodings = project.mask
      ? [{ format: 'png', bit_depth: 16, compression: 'high' },
        { format: 'png', profile: 'display_p3', gamut_mapping: 'luminance_preserving', bit_depth: 16 },
        { format: 'tiff', profile: 'linear_srgb', bit_depth: 16, compression: 'deflate' }]
      : [{ format: 'jpeg', jpeg_quality: 83, alpha_handling: 'composite_white', metadata: 'strip' }];
    metrics.exports = [];
    for (const encoding of encodings) {
      metrics.exports.push(await verifyExport(page, project, encoding, location));
    }
    if (project.changedGeometry) {
      metrics.croppedExport = await verifyExport(page, project, { format: 'png' }, location, {
        revision: project.changedGeometry, initialDimensions: metrics.exports[0],
      });
      assert.equal(metrics.croppedExport.width, 240);
      assert.equal(metrics.croppedExport.height, 190);
      await matches(page, '#id-b', `^${project.selected.slice(0, 7)}$`);
      await frame(page, project.saved);
    }
    await page.locator('#view-b').click();
    await frame(page, project.selected);
    assert.deepEqual(await fingerprintTree(initial), before, 'Snapshot review must leave every file unchanged');

    const [firstCollision] = project.collision ?? [];
    if (firstCollision) {
      await page.locator('#baseline').selectOption(firstCollision.id);
      await matches(page, '#id-a', new RegExp(`^${firstCollision.id.slice(0, 7)}$`));
    }
    const next = project.addFollowup();
    assert.equal(project.hasSaved(), project.saved);
    await page.locator(`#revision-list [data-revision="${next}"]`).waitFor({ state: 'hidden' });
    await importSnapshot(page, await snapshot(project, join(location, 'edited', basename(project.document))));
    await openHistory(page);
    await page.locator('#all-revisions').click();
    await revisionButton(page, next);
    await matches(page, '#id-b', project.selected.slice(0, 7));
    if (firstCollision) {
      for (const { id } of project.collision) {
        await page.locator('#revision-list').getByText(id.slice(0, 8), { exact: true }).waitFor();
      }
      await matches(page, '#id-a', new RegExp(`^${firstCollision.id.slice(0, 8)}$`));
      await page.locator('#copy-a').click();
      assert.equal(await readClipboard(), firstCollision.id);
      await page.locator('#compare-saved').click();
    }
    await matches(page, '#id-a', project.saved.slice(0, 7));

    project.saveFollowup(next);
    await importSnapshot(page, await snapshot(project, join(location, 'saved', basename(project.document))));
    await matches(page, '#update-status', /saved/);
    await matches(page, '#id-a', project.saved.slice(0, 7));
    await matches(page, '#id-b', project.selected.slice(0, 7));
    await page.locator('#compare-saved').click();
    await matches(page, '#id-a', next.slice(0, 7));
    assert.equal(project.hasSaved(), next);
    metrics.httpRequests = verifyTraffic();
  } finally {
    await context.close();
  }
}

async function pickerBridge(page, document, permissions, reviewId = null) {
  if (reviewId) {
    assert.match(reviewId, /^[a-f0-9]{64}$/);
    const directory = join(document, 'review');
    const filename = 'feedback-' + reviewId + '.json';
    await page.exposeFunction('createReviewEntry', async parts => {
      if (parts.join('/') === 'review') await mkdir(directory, { recursive: true });
      else {
        assert.deepEqual(parts, ['review', filename]);
        await writeFile(join(directory, filename), '', { flag: 'a' });
      }
    });
    await page.exposeFunction('commitReviewFeedback', async (parts, contents) => {
      assert.deepEqual(parts, ['review', filename]);
      const temporary = join(directory, filename + '.tmp');
      await writeFile(temporary, contents, { flag: 'wx' });
      await rename(temporary, join(directory, filename));
    });
  }
  await page.exposeFunction('readLocalProjectEntry', async (parts, kind) => {
    assert.ok(parts.every(part => /^[\w. -]+$/.test(part) && part !== '.' && part !== '..'));
    const path = join(document, ...parts);
    try {
      const stat = await lstat(path);
      if (kind === 'directory' && stat.isDirectory()) return { name: basename(path) };
      if (kind === 'file' && stat.isFile()) {
        return { name: basename(path), bytes: (await readFile(path)).toString('base64'), mtime: stat.mtimeMs };
      }
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
    }
    return null;
  });
  await page.exposeFunction('readLocalProjectPermission', request => {
    if (request) permissions.value = 'granted';
    return permissions.value;
  });
  await page.addInitScript(({ folder, reviewId }) => {
    function checkOptions(options) {
      if (options?.mode !== 'read' && !(reviewId && options?.mode === 'readwrite')) throw Error('Unexpected folder access mode');
    }
    const handles = (parts, kind) => ({
      kind,
      name: parts.at(-1) ?? folder,
      async isSameEntry(other) { return this === other; },
      async queryPermission(options) { checkOptions(options); return readLocalProjectPermission(false); },
      async requestPermission(options) { checkOptions(options); return readLocalProjectPermission(true); },
      async createWritable(options) {
        if (!reviewId || options.mode !== 'exclusive') throw Error('Expected exclusive feedback access');
        let contents;
        return {
          async write(value) { contents = value; },
          async close() { await commitReviewFeedback(parts, contents); },
          async abort() {},
        };
      },
      async getFile() {
        const entry = await readLocalProjectEntry(parts, 'file');
        if (!entry) throw new DOMException('Missing file', 'NotFoundError');
        const bytes = Uint8Array.from(atob(entry.bytes), value => value.charCodeAt(0));
        return new File([bytes], entry.name, { lastModified: entry.mtime });
      },
    });
    function directory(parts) {
      const handle = handles(parts, 'directory');
      handle.getDirectoryHandle = async (name, options) => {
        if (options?.create) await createReviewEntry([...parts, name]);
        return directory([...parts, name]);
      };
      handle.getFileHandle = async (name, options) => {
        if (options?.create) await createReviewEntry([...parts, name]);
        return handles([...parts, name], 'file');
      };
      return handle;
    }
    const root = directory([]);
    window.showDirectoryPicker = async options => {
      checkOptions(options);
      return root;
    };
  }, { folder: basename(document), reviewId });
}

async function openFolder(page, project, url, permissions) {
  if (!pickerCommand) await pickerBridge(page, project.document, permissions);
  await page.bringToFront();
  await page.goto(url);
  if (pickerCommand) {
    assert.equal(await page.evaluate(() => typeof window.showDirectoryPicker), 'function');
  }
  await page.locator('#welcome-open').click();
  if (pickerCommand) await run(pickerCommand, [project.document]);
  await matches(page, '#project-mode', /live/);
  await frame(page, project.saved);
}

async function liveFlow(browser, url, project, screenshot, metrics) {
  const { context, verifyTraffic } = await browserContext(browser, url);
  const permissions = { value: 'granted' };
  try {
    const first = await context.newPage();
    const second = await context.newPage();
    const started = performance.now();
    await openFolder(first, project, url, permissions);
    metrics.openMs = Math.round(performance.now() - started);
    if (pickerCommand) {
      // The browser restores the granted handle when another tab opens this origin.
      await second.bringToFront();
      await second.goto(url);
      await frame(second, project.saved);
    } else {
      await openFolder(second, project, url, permissions);
    }
    const before = await fingerprintTree(project.document);
    await first.bringToFront();
    await review(first, project, screenshot, metrics);
    await choose(second, project.selected);
    await second.locator('#compare-saved').click();
    const image = await canvasData(first);
    await first.locator('#refresh').click();
    assert.deepEqual(await fingerprintTree(project.document), before, 'Live review must leave every file unchanged');

    const manifest = join(project.document, 'manifest.json');
    await rename(manifest, manifest + '.interrupted');
    try {
      await first.locator('#refresh').click();
      await matches(first, '#notice-message', /manifest|stale|last read/);
      assert.deepEqual(await canvasData(first), image, 'An interrupted read must keep the complete prior frame');
    } finally {
      await rename(manifest + '.interrupted', manifest);
    }
    await first.locator('#refresh').click();
    await first.locator('#notice').waitFor({ state: 'hidden' });
    if (!pickerCommand) {
      permissions.value = 'denied';
      await first.locator('#refresh').click();
      await first.locator('#reconnect').waitFor();
      assert.deepEqual(await canvasData(first), image, 'Permission loss must not erase the last preview');
      await first.locator('#reconnect').click();
      await first.locator('#notice').waitFor({ state: 'hidden' });
    }

    const label = 'Lifted coastal highlights';
    const savedLabel = 'Reference look';
    assert.equal(project.labelRevision(project.selected, label).label, label);
    assert.equal(project.labelRevision(project.saved, savedLabel).label, savedLabel);
    await first.locator('#refresh').click();
    await matches(first, `.revision-card[data-revision="${project.selected}"] .revision-summary`, label);
    assert.equal((await canvasData(first)).digest, image.digest);
    await matches(first, '#name-a-assigned', savedLabel);
    await matches(first, '#name-b-assigned', label);
    await first.locator('#side-by-side').click();
    await matches(first, '#comparison-caption-a-assigned', savedLabel);
    await matches(first, '#comparison-caption-b-assigned', label);
    await first.locator('#fullscreen-view').click();
    await matches(first, '#fullscreen-caption-assigned', label);
    await first.locator('#exit-fullscreen').click();
    await first.locator('#fullscreen').waitFor({ state: 'hidden' });
    await first.locator('#view-b').click();

    const next = project.addFollowup();
    await first.bringToFront();
    await first.locator('#all-revisions').click();
    await revisionButton(first, next);
    await matches(first, '#update-status', /new|candidate|added/);
    assert.equal(project.hasSaved(), project.saved);
    await second.bringToFront();
    await second.locator('#refresh').click();
    await openHistory(second);
    await second.locator('#all-revisions').click();
    await revisionButton(second, next);
    for (const page of [first, second]) {
      await matches(page, '#id-a', project.saved.slice(0, 7));
      await matches(page, '#id-b', project.selected.slice(0, 7));
    }

    project.saveFollowup(next);
    for (const page of [first, second]) {
      await page.bringToFront();
      await page.locator('#refresh').click();
      await matches(page, '#update-status', /saved/);
      await matches(page, '#id-a', project.saved.slice(0, 7));
      await matches(page, '#id-b', project.selected.slice(0, 7));
      await page.locator('#compare-saved').click();
      await matches(page, '#id-a', next.slice(0, 7));
    }
    assert.equal(project.hasSaved(), next);
    metrics.httpRequests = verifyTraffic();
  } finally {
    await context.close();
  }
}

async function fallbackFlow(browser, url, project, location, screenshot) {
  const { context, verifyTraffic } = await browserContext(browser, url);
  try {
    const page = await context.newPage();
    await page.goto(url);
    const native = project.render(project.saved, { long_edge: 256 });
    const folder = await snapshot(project, join(location, basename(project.document)), {
      includeCache: true,
    });
    const { manifest } = await readProject(folder);
    await rm(join(folder, objectPath(manifest.source.identity.digest)));
    const before = await fingerprintTree(folder);
    await importSnapshot(page, folder);
    await frame(page, project.saved, { fallback: true });
    await matches(page, '#notice-message', /embedded source is missing/);
    await page.locator('#show-export').click();
    await matches(page, '#export-status', /embedded source is missing/);
    const selector = page.locator('#export-revision-select');
    assert.equal(await selector.inputValue(), project.saved);
    await selector.selectOption(project.selected);
    assert.ok(await page.locator('#download-export').isDisabled());
    // Exercise the manual-copy path, which also keeps the full CLI request visible.
    await page.evaluate(() => {
      navigator.clipboard.writeText = async () => { throw new Error('Clipboard denied'); };
    });
    await page.locator('#copy-export').click();
    const request = page.locator('#export-request');
    await request.waitFor();
    const [, json] = (await request.inputValue()).split('\n\n');
    assert.deepEqual(JSON.parse(json), {
      document: basename(project.document), revision: project.selected, profile: 'srgb', format: 'png',
      bit_depth: 8, alpha_handling: 'auto', compression: 'auto', metadata: 'color_only',
      destination: 'png16-' + project.selected.slice(0, 7) + '.png',
    });
    await page.locator('#close-export').click();
    await page.screenshot({ path: screenshot });
    await verifyRemoveDraft(page, project, project.saved, native.frame);
    assert.deepEqual(await fingerprintTree(folder), before);
    verifyTraffic();
    return { width: native.frame.width, height: native.frame.height, digest: native.preview.digest };
  } finally {
    await context.close();
  }
}

async function linkedSourceFlow(browser, url, location) {
  await mkdir(location, { recursive: true });
  const document = join(location, 'working.quanta');
  const folder = join(location, 'review.quanta');
  const source = join(repository, 'tests/fixtures/orientation/portrait-6.jpg');
  const { head } = cli(binary, 'open', { document, source, source_mode: 'linked' });
  cli(binary, 'render', { document, revision: head, long_edge: 256, linked_source: source });
  cli(binary, 'backup', { document, destination: folder, review_revisions: [head], linked_source: source });
  const before = await fingerprintTree(folder);
  const { context, verifyTraffic } = await browserContext(browser, url);
  try {
    const page = await context.newPage();
    await page.goto(url);
    await importSnapshot(page, folder);
    await frame(page, head, { fallback: true });
    await matches(page, '#preview-status', 'Native preview fallback from review bundle');
    await page.locator('#choose-linked-source').waitFor();
    const picker = page.locator('#linked-source-input');
    await picker.setInputFiles({ name: 'different.jpg', mimeType: 'image/jpeg', buffer: Buffer.from('Different bytes') });
    await matches(page, '#notice-message', 'differs from the recorded original');
    await picker.setInputFiles(source);
    await matches(page, '#preview-status', 'Browser preview');
    await page.locator('#notice').waitFor({ state: 'hidden' });
    assert.deepEqual(await fingerprintTree(folder), before);
    verifyTraffic();
  } finally {
    await context.close();
  }
}

async function checkZoomAndPan(page, photoSelector, areaSelector, checkOtherPane) {
  const selector = `${photoSelector} canvas[data-preview]`;
  const preview = page.locator(selector);
  await preview.hover();
  const fitted = await preview.boundingBox();
  const area = await page.locator(areaSelector).boundingBox();
  const horizontal = fitted.width / area.width > fitted.height / area.height;
  const axis = horizontal ? 'x' : 'y';
  const size = horizontal ? 'width' : 'height';
  const center = { x: Math.round(area.x + area.width / 2), y: Math.round(area.y + area.height / 2) };
  const offset = 24;
  const anchor = { ...center, [axis]: center[axis] + offset };
  const move = ({ x, y }) => page.mouse.move(x, y);
  const near = (actual, expected, message) => {
    assert.ok(Math.abs(actual - expected) < 2, `${photoSelector}: ${message} (${actual} vs ${expected})`);
  };

  await move(anchor);
  await page.mouse.wheel(0, -350);
  await page.waitForFunction(({ selector, fitted }) => {
    return document.querySelector(selector).getBoundingClientRect().width > fitted * 1.5;
  }, { selector, fitted: fitted.width });
  const zoomed = await preview.boundingBox();
  const imagePoint = (anchor[axis] - fitted[axis]) / fitted[size];
  near(zoomed[axis] + imagePoint * zoomed[size], anchor[axis], 'Wheel zoom should keep the point under the pointer');

  await move(center);
  await page.mouse.down();
  await move(anchor);
  const dragged = await preview.boundingBox();
  near(dragged[axis], zoomed[axis] + offset, 'Dragging should move the photograph with the pointer');
  near(dragged[size], zoomed[size], 'Dragging should preserve the zoom');
  await checkOtherPane?.();

  await move({ ...center, [axis]: area[axis] - 12 });
  await page.mouse.up();
  const atEdge = await preview.boundingBox();
  near(atEdge[axis] + atEdge[size], area[axis] + area[size], 'Dragging outside the pane should clamp at the image edge');
  await move(center);
  assert.deepEqual(await preview.boundingBox(), atEdge, 'Releasing outside the pane should end the drag');
  const revision = await preview.getAttribute('data-revision');
  await page.keyboard.press(horizontal ? 'ArrowLeft' : 'ArrowUp');
  assert.ok((await preview.boundingBox())[axis] > atEdge[axis], 'An arrow key should pan the focused photograph');
  assert.equal(await preview.getAttribute('data-revision'), revision);

  await page.mouse.wheel(0, 700);
  await page.waitForFunction(({ selector, fitted }) => {
    return Math.abs(document.querySelector(selector).getBoundingClientRect().width - fitted) < 1;
  }, { selector, fitted: fitted.width });
  const reset = await preview.boundingBox();
  near(reset.x, fitted.x, 'Returning to fit should center the photograph horizontally');
  near(reset.y, fitted.y, 'Returning to fit should center the photograph vertically');
  await page.mouse.down();
  await move(anchor);
  await page.mouse.up();
  assert.deepEqual(await preview.boundingBox(), reset, 'Dragging a fitted photograph should leave it centered');
}

async function checkZoomControls(page, project) {
  const preview = page.locator(mainCanvas);
  const fit = page.locator('#zoom-fit');
  const out = page.locator('#zoom-out');
  const zoomIn = page.locator('#zoom-in');
  const fitted = await preview.boundingBox();
  assert.equal(await fit.getAttribute('aria-pressed'), 'true');
  assert.ok(await out.isDisabled());
  await zoomIn.click();
  assert.ok((await preview.boundingBox()).width > fitted.width);
  assert.equal(await fit.getAttribute('aria-pressed'), 'false');
  await page.locator('#photo').evaluate(image => image.focus({ preventScroll: true }));
  await page.keyboard.press('ArrowUp');
  const framing = await preview.boundingBox();
  await page.locator('#view-a').click();
  await frame(page, project.base);
  assert.deepEqual(await preview.boundingBox(), framing, 'Switching between matching revisions should retain framing');
  await page.locator('#view-b').click();
  await frame(page, project.selected);
  await out.click();
  assert.deepEqual(await preview.boundingBox(), fitted);
  await zoomIn.click();
  await fit.click();
  assert.deepEqual(await preview.boundingBox(), fitted);
  assert.equal(await page.locator('#zoom-level').textContent(), '1×');
}

async function checkActualPixelPan(page, focusY) {
  const area = page.locator('#actual-pixel-area');
  const scroll = await area.evaluate(element => ({
    top: element.scrollTop, height: element.clientHeight, content: element.scrollHeight,
  }));
  const range = scroll.content - scroll.height;
  if (range <= 0) return;
  const expected = Math.max(0, Math.min(range, focusY * scroll.content - scroll.height / 2));
  assert.ok(Math.abs(scroll.top - expected) < 2, 'Actual pixels should preserve the vertical focus of the preview');
  if (range - scroll.top < 40) return;

  const { x, y, width, height } = await area.boundingBox();
  await page.mouse.move(x + width / 2, y + height / 2);
  await page.mouse.down();
  await page.mouse.move(x + width / 2, y + height / 2 - 40);
  await page.mouse.up();
  await page.waitForFunction(top => document.querySelector('#actual-pixel-area').scrollTop === top + 40, scroll.top);
}

async function reviewLinkFlow(browser, url, location) {
  const project = await stageProject(binary, repository, join(location, 'linked'), 'png16');
  const different = await stageProject(binary, repository, join(location, 'different'), 'png16');
  assert.equal(project.selected, different.selected, 'Independent project should share revision IDs');
  const old = await snapshot(project, join(location, 'old', basename(project.document)));
  const other = await snapshot(different, join(location, 'other', basename(project.document)));
  const revision = project.addFollowup();
  const current = await snapshot(project, join(location, 'renamed.quanta'));
  const exact = cli(binary, 'review-link', { document: project.document, revision });
  const projectOnly = cli(binary, 'review-link', { document: project.document });
  const { context, verifyTraffic } = await browserContext(browser, url);
  try {
    const page = await context.newPage();
    await page.goto(new URL('../', url).href + exact.fragment);
    await page.waitForURL(url + exact.fragment);
    await matches(page, '#welcome-description', 'png16.quanta');
    await pickSnapshot(page, other);
    await matches(page, '#notice-message', 'does not match');
    await page.locator('#workspace').waitFor({ state: 'hidden' });
    await pickSnapshot(page, old);
    await matches(page, '#notice-message', `does not contain revision ${revision}`);
    await page.locator('#workspace').waitFor({ state: 'hidden' });
    await pickSnapshot(page, current);
    await frame(page, revision);
    await matches(page, '#id-a', project.selected.slice(0, 7));
    await revisionButton(page, revision);
    await page.evaluate(hash => { location.hash = hash; }, projectOnly.fragment);
    await frame(page, project.saved);
    await page.goBack();
    await frame(page, revision);
    const mistyped = revision.slice(0, -1) + (revision.endsWith('0') ? '1' : '0');
    await page.evaluate(hash => { location.hash = hash; }, exact.fragment.replace(revision, mistyped));
    await matches(page, '#notice-message', `does not contain revision ${mistyped}`);
    await page.locator('#clear-review-link').click();
    await frame(page, project.saved);
    verifyTraffic();
  } finally {
    await context.close();
  }
}

async function multiRevisionReview(browser, url, location, live) {
  const project = await stageProject(binary, repository, location, 'png16');
  const { document, base, selected, saved } = project;
  const followup = project.addFollowup();
  const { review, fragment } = cli(binary, 'review-create', { document, title: 'Two treatments', items: [
    { candidate_revision: followup, baseline_revision: base },
    { candidate_revision: saved, baseline_revision: selected },
  ] });
  const comments = ['Lift the shadow detail.', 'Keep the highlights.'];
  const { context, verifyTraffic } = await browserContext(browser, url);
  try {
    const page = await context.newPage();
    if (live && !pickerCommand) await pickerBridge(page, document, { value: 'granted' }, review.id);
    await page.goto(url + fragment);
    if (live) {
      await page.locator('#welcome-open').click();
      if (pickerCommand) await run(pickerCommand, [document]);
    } else {
      await pickSnapshot(page, document);
    }
    for (const [index, item] of review.items.entries()) {
      if (index) await page.locator('#review-next').click();
      await page.locator(`#comparison-photo-a canvas[data-revision="${item.baseline_revision}"]`).waitFor();
      await page.locator(`#comparison-photo-b canvas[data-revision="${item.candidate_revision}"]`).waitFor();
      await page.locator('#review-comment').fill(comments[index]);
    }
    await page.locator('#review-previous').click();
    assert.equal(await page.locator('#review-comment').inputValue(), comments[0]);
    await page.locator('#review-summary-open').click();
    for (const comment of comments) await matches(page, '#review-summary-items', comment);
    let receipt;
    if (live) {
      await page.locator('#review-submit').click();
      await matches(page, '#review-feedback-heading', 'Submitted feedback');
      const history = cli(binary, 'review-read', { document }).reviews;
      assert.equal(history.length, 1);
      receipt = history[0].submission;
    } else {
      const [download] = await Promise.all([
        page.waitForEvent('download'), page.locator('#review-submit').click(),
      ]);
      assert.equal(download.suggestedFilename(), `feedback-${review.id}.json`);
      receipt = JSON.parse(await readFile(await download.path(), 'utf8'));
      assert.equal(cli(binary, 'review-read', { document }).reviews[0].submission, null);
    }
    assert.equal(receipt.review_id, review.id);
    assert.deepEqual(receipt.comments, review.items.map(({ id }, index) => ({ item_id: id, comment: comments[index] })));
    verifyTraffic();
  } finally {
    await context.close();
  }
}

async function rendererParity(browser, url, project, name, revision, settings = {}) {
  const { context, verifyTraffic } = await browserContext(browser, url);
  try {
    const page = await context.newPage();
    await page.goto(url);
    const native = project.render(revision, settings);
    const { manifest, manifestText, reader } = await readProject(project.document);
    const bytes = Buffer.from(await reader.readSource()).toString('base64');
    const blobs = {};
    if (project.mask) {
      const mask = manifest.masks[project.mask];
      blobs[mask.kind.digest] = Buffer.from(await reader.readBlob(mask.kind.digest)).toString('base64');
    }
    const alternatingBranch = name === 'crop' ? project.saved : null;
    const result = await page.evaluate(async ({ manifest, manifestText, bytes, blobs, revision, settings, alternatingBranch }) => {
      const { RenderClient } = await import('../render-client.js');
      const decode = base64 => Uint8Array.from(atob(base64), character => character.charCodeAt(0)).buffer;
      const client = new RenderClient();
      let sourceReads = 0;
      let rasterReads = 0;
      client.setProject({
        key: 'qualification', manifest, manifestText, source: { state: 'ready' },
        reader: {
          async readSource() { sourceReads++; return decode(bytes); },
          async readBlob(id) { rasterReads++; return decode(blobs[id]); },
        },
      });
      const frame = await client.render(revision, settings, { priority: 'display' });
      let reuse;
      if (alternatingBranch) {
        const other = await client.render(alternatingBranch, { long_edge: 98 });
        const repeated = await client.render(revision, { long_edge: 97 });
        reuse = { sourceReads, rasterReads, inactive: other.timings.residency, repeated: repeated.timings.residency,
          pixelDigest: repeated.receipt.pixel_digest };
      }
      client.dispose();
      return { receipt: frame.receipt, width: frame.width, height: frame.height, timings: frame.timings, source: frame.source, reuse };
    }, { manifest, manifestText, bytes, blobs, revision, settings, alternatingBranch });
    assert.equal(result.source, 'wasm');
    assert.equal(result.width, native.frame.width);
    assert.equal(result.height, native.frame.height);
    assert.equal(result.receipt.settings.renderer_version, native.settings.renderer_version);
    assert.equal(result.receipt.pixel_digest, native.pixel_digest, `Native vs WASM float pixel digest for ${name}`);
    if (alternatingBranch) {
      assert.equal(result.reuse.sourceReads, 1);
      assert.equal(result.reuse.rasterReads, 1);
      assert.equal(result.reuse.inactive.raster_count, 1);
      assert.ok(result.reuse.repeated.checkpoints.hits > result.timings.residency.checkpoints.hits);
      const repeated = project.render(revision, { long_edge: 97 });
      assert.equal(result.reuse.pixelDigest, repeated.pixel_digest);
    }
    verifyTraffic();
    return { name, width: result.width, height: result.height, digest: native.pixel_digest, timings: result.timings,
      reuse: result.reuse };
  } finally {
    await context.close();
  }
}

const engines = {
  chromium: { engine: chromium, live: true, executable: process.env.QUANTA_CHROMIUM_EXECUTABLE },
  chrome: { engine: chromium, live: true, channel: 'chrome', executable: process.env.QUANTA_CHROME_EXECUTABLE },
  edge: { engine: chromium, live: true, channel: 'msedge', executable: process.env.QUANTA_EDGE_EXECUTABLE },
  firefox: { engine: firefox, live: false },
  webkit: { engine: webkit, live: false },
};

const working = await mkdtemp(join(tmpdir(), 'quanta-viewer-'));
await mkdir(output, { recursive: true });
const build = JSON.parse(await readFile(join(site, 'version.json')));
const { server, siteUrl, url } = await serveViewer(site);
const report = { build, results: [] };
try {
  for (const browserName of browserNames) {
    const capability = engines[browserName];
    assert.ok(capability, `Unknown browser ${browserName}`);
    const { engine, live, executable, channel } = capability;
    const record = { browser: browserName, liveAccess: live ? (pickerCommand ? 'platform-picker' : 'test-directory-bridge') : null, checks: [] };
    report.results.push(record);
    let browser;
    try {
      browser = await engine.launch({
        headless: !(live && pickerCommand),
        ...(executable ? { executablePath: executable } : channel ? { channel } : {}),
      });
      record.version = browser.version();
      const location = join(working, browserName);
      if (browserName === browserNames[0]) {
        const check = { mode: 'pages-routes' };
        record.checks.push(check);
        console.log(`Checking ${browserName}-pages-routes`);
        try {
          check.httpRequests = await pagesRoutes(browser, siteUrl, url, build);
          check.result = 'pass';
        } catch (error) {
          check.error = error.stack;
          console.error(error);
          process.exitCode = 1;
        }
      }
      for (const format of ['jpeg', 'png']) {
        if (live) {
          const check = { format, mode: 'live' };
          record.checks.push(check);
          const label = `${browserName}-${format}-live`;
          console.log(`Checking ${label}`);
          try {
            const project = await stageProject(binary, repository, join(location, label), format);
            await liveFlow(browser, url, project, join(output, label + '.png'), check);
            check.result = 'pass';
          } catch (error) {
            check.error = error.stack;
            console.error(error);
            process.exitCode = 1;
          }
        }
        const check = { format, mode: 'snapshot' };
        record.checks.push(check);
        const label = `${browserName}-${format}-snapshot`;
        console.log(`Checking ${label}`);
        try {
          const project = await stageProject(binary, repository, join(location, label), format);
          await snapshotFlow(browser, capability, url, project, join(location, label), join(output, label + '.png'), check);
          check.result = 'pass';
        } catch (error) {
          check.error = error.stack;
          console.error(error);
          process.exitCode = 1;
        }
      }
      if (browserName === browserNames.find(name => name === 'chromium' || name === 'chrome')) {
        const check = { mode: 'large-export' };
        record.checks.push(check);
        console.log(`Checking ${browserName}-large-export`);
        try {
          check.export = await largeExportFlow(browser, url, join(location, 'large-export'));
          check.result = 'pass';
        } catch (error) {
          check.error = error.stack;
          console.error(error);
          process.exitCode = 1;
        }
      }
      {
        const check = { mode: 'review-link' };
        record.checks.push(check);
        try {
          await reviewLinkFlow(browser, url, join(location, 'review-link'));
          await multiRevisionReview(browser, url, join(location, 'snapshot-review'), false);
          if (live) await multiRevisionReview(browser, url, join(location, 'live-review'), true);
          check.result = 'pass';
        } catch (error) {
          check.error = error.stack;
          console.error(error);
          process.exitCode = 1;
        }
      }
      if (browserName === browserNames[0]) {
        const linked = { mode: 'linked-source-review' };
        record.checks.push(linked);
        try {
          await linkedSourceFlow(browser, url, join(location, 'linked-source-review'));
          linked.result = 'pass';
        } catch (error) {
          linked.error = error.stack;
          console.error(error);
          process.exitCode = 1;
        }
        const author = { mode: 'remove-author' };
        record.checks.push(author);
        try {
          const directory = join(location, 'remove-author');
          const project = await stageProject(binary, repository, directory, 'orientation');
          await removeAuthorFlow(browser, url, project, directory);
          author.result = 'pass';
        } catch (error) {
          author.error = error.stack;
          console.error(error);
          process.exitCode = 1;
        }
        const check = { mode: 'native-fallback' };
        record.checks.push(check);
        try {
          const location = join(working, browserName, 'fallback');
          const project = await stageProject(binary, repository, location, 'png16');
          check.preview = await fallbackFlow(browser, url, project, join(location, 'without-source'), join(output, browserName + '-native-fallback.png'));
          check.result = 'pass';
        } catch (error) {
          check.error = error.stack;
          console.error(error);
          process.exitCode = 1;
        }
        for (const scenario of ['orientation', 'icc', 'png16', 'mask', 'crop', 'retouch', 'remove']) {
          const check = { mode: 'renderer-parity', scenario };
          record.checks.push(check);
          try {
            const format = ['mask', 'crop', 'retouch', 'remove'].includes(scenario) ? 'png' : scenario;
            const project = await stageProject(binary, repository, join(location, scenario), format, {
              includeRemoval: scenario === 'remove',
            });
            const revisions = { retouch: project.retouch, crop: project.changedGeometry, remove: project.removed };
            const revision = scenario in revisions ? revisions[scenario] : project.selected;
            assert.ok(revision, `Revision for renderer parity scenario ${scenario}`);
            const settings = scenario === 'mask' ? { long_edge: 96, coverage: project.mask } : { long_edge: 96 };
            check.parity = await rendererParity(browser, url, project, scenario, revision, settings);
            check.result = 'pass';
          } catch (error) {
            check.error = error.stack;
            console.error(error);
            process.exitCode = 1;
          }
        }
      }
    } catch (error) {
      record.error = error.stack;
      process.exitCode = 1;
    } finally {
      await browser?.close();
    }
    console.log(JSON.stringify(record, null, 2));
  }
} finally {
  server.close();
  await writeFile(join(output, 'report.json'), JSON.stringify(report, null, 2) + '\n');
  await rm(working, { force: true, recursive: true });
}
