import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setTimeout } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { launchBrowser } from './local-browser.mjs';
import { privateTools, serveReviewApp, startMcp } from './mcp-app-host.mjs';

const binary = resolve(process.argv[2]);
const [previewTool, submitTool] = privateTools;
const appOpenTool = 'quanta_review_app_open';
const resourceUri = 'ui://quanta/review.html';
const mimeType = 'text/html;profile=mcp-app';
const uiExtension = 'io.modelcontextprotocol/ui';
const tokenKey = 'quanta/reviewToken';
const submissionKey = 'quanta/reviewSubmission';
const revisionLabels = ['Bright exposure', 'Dark exposure'];
const source = fileURLToPath(new URL('../fixtures/segmentation-held-out/espresso-saucer.png', import.meta.url));
const output = process.env.QUANTA_MCP_APP_TEST_OUTPUT;

async function waitFor(description, read) {
  for (let attempt = 0; attempt < 300; attempt++) {
    const value = await read();
    if (value) return value;
    await setTimeout(50);
  }
  assert.fail(`Timed out waiting for ${description}`);
}

function success(result) {
  assert.ok(!result.isError, JSON.stringify(result.structuredContent));
  return result.structuredContent;
}

function toolError(result, code) {
  assert.equal(result.isError, true);
  assert.equal(result.structuredContent.error.code, code);
  assert.ok(result.content.every(block => block.type === 'text'), 'Errors must not expose preview images');
}

async function discoverApp(mcp) {
  assert.ok(mcp.initialize.capabilities.resources);
  assert.deepEqual(mcp.initialize.capabilities.extensions[uiExtension].mimeTypes, [mimeType]);
  const { tools } = await mcp.result('tools/list');
  const byName = new Map(tools.map(tool => [tool.name, tool]));
  for (const name of ['quanta_review_create', appOpenTool]) {
    const { ui } = byName.get(name)._meta;
    assert.equal(ui.resourceUri, resourceUri);
    assert.deepEqual(ui.visibility, ['model']);
  }
  for (const [name, fields] of [[previewTool, ['item_id', 'token']], [submitTool, ['comments', 'token']]]) {
    const tool = byName.get(name);
    assert.deepEqual(tool._meta.ui.visibility, ['app']);
    assert.deepEqual(Object.keys(tool.inputSchema.properties).sort(), fields);
  }
  assert.deepEqual(byName.get('quanta_studio')._meta['openai/ui'].entrypoints, [{type:'global'},{type:'thread'}]);
  assert.equal(byName.get('quanta_workflow_search').annotations.readOnlyHint, true);
  assert.equal(mcp.initialize.capabilities.extensions['openai/settings'].readTool, 'quanta_preferences');
  const { resources } = await mcp.result('resources/list');
  assert.equal(resources.find(resource => resource.uri === resourceUri)?.mimeType, mimeType);
  const { contents } = await mcp.result('resources/read', { uri: resourceUri });
  assert.equal(contents.length, 1);
  assert.equal(contents[0].uri, resourceUri);
  assert.equal(contents[0].mimeType, mimeType);
  assert.ok(contents[0].text.includes('Quanta'));
  for (const domains of Object.values(contents[0]._meta.ui.csp)) assert.deepEqual(domains, []);
  const missing = await mcp.request('resources/read', { uri: 'ui://quanta/unavailable.html' });
  assert.ok(missing.error);
  return contents[0].text;
}

async function stageReview(mcp, document) {
  const { head } = await mcp.success('quanta_open', { document, source });
  const edit = async (ev) => (await mcp.success('quanta_apply', {
    document, base_revision: head,
    edits: [{ action: 'insert', node: { id: 'exposure', type: 'exposure', version: 1, params: { ev } } }],
  })).revision.id;
  const brighter = await edit(0.9);
  const darker = await edit(-0.7);
  for (const [index, revision] of [brighter, darker].entries()) {
    await mcp.success('quanta_label', { document, revision, label: revisionLabels[index] });
  }
  return {
    head,
    request: { document, title: 'Espresso exposure review', items: [
      { baseline_revision: head, candidate_revision: brighter },
      { baseline_revision: brighter, candidate_revision: darker },
    ] },
  };
}

function checkFallback(launch, document) {
  const review = success(launch);
  assert.deepEqual(Object.keys(review).sort(), ['fragment', 'project_id', 'project_name', 'review', 'url']);
  const url = new URL(review.url);
  assert.equal(url.origin + url.pathname, 'https://quantaedit.com/studio/local');
  assert.equal(url.hash, review.fragment);
  assert.ok(url.hash.startsWith('#review?'));
  const parameters = new URLSearchParams(url.hash.slice('#review?'.length));
  assert.equal(parameters.get('project'), review.project_id);
  assert.equal(parameters.get('review'), review.review.id);
  assert.equal(parameters.get('name'), review.project_name);
  for (const text of [JSON.stringify(review), JSON.stringify(launch.content)]) {
    assert.ok(!text.includes(document), 'The Review App must not expose an absolute project path');
    if (launch._meta?.[tokenKey]) assert.ok(!text.includes(launch._meta[tokenKey]), 'Review tokens must stay in _meta');
  }
}

async function checkStudioHandoff(sandbox, browser, mcp, launch, document) {
  const body = success(launch);
  const revisions = new Set(body.review.items.flatMap(item => [item.candidate_revision, item.baseline_revision]));
  await mcp.success('quanta_backup', {
    document, destination: document + '.snapshot', review_revisions: [...revisions],
  });
  for (const code of ['preview_too_large', 'review_session_expired']) {
    const unavailable = {
      call: async name => {
        assert.equal(name, previewTool);
        return { isError: true, structuredContent: { error: { code, message: code, retryable: false } } };
      },
    };
    const host = await sandbox.open(browser, unavailable, { theme: 'light', viewport: { width: 375, height: 812 } });
    try {
      await host.show(launch);
      const { frame } = host;
      await waitFor(code, async () => (await frame.locator('#preview-message').textContent()) === code);
      const link = frame.getByRole('link', { name: 'Open in Studio' });
      assert.equal(await link.getAttribute('href'), body.url);
      await link.click();
      const event = await waitFor('local Studio fallback', async () => (
        (await host.events()).find(({ method }) => method === 'ui/open-link')
      ));
      assert.equal(event.params.url, body.url);
      host.verify();
    } finally {
      await host.close();
    }
  }
}

async function checkPrivateTools(mcp, request, launch) {
  const token = launch._meta[tokenKey];
  assert.ok(typeof token === 'string' && token.length > 0);
  const { review, project_name } = success(launch);
  assert.equal(project_name, 'Espresso.quanta');
  assert.deepEqual(review.items.map(({ baseline_revision, candidate_revision }) => ({
    baseline_revision, candidate_revision,
  })), request.items);
  const other = await mcp.success('quanta_review_create', { ...request, title: 'Another review' });
  toolError(await mcp.call(previewTool, { token: '0'.repeat(token.length), item_id: review.items[0].id }), 'review_session_expired');
  toolError(await mcp.call(previewTool, { token, item_id: review.items[0].id, path: request.document }), 'invalid_request');
  toolError(await mcp.call(previewTool, { token, item_id: other.review.items[0].id }), 'invalid_request');
  const comments = review.items.map(({ id }) => ({ item_id: id, comment: 'Example comment' }));
  for (const invalid of [[], [...comments].reverse(), [{ ...comments[0], comment: 'é'.repeat(2049) }, comments[1]]]) {
    toolError(await mcp.call(submitTool, { token, comments: invalid }), 'invalid_review_submission');
  }
  const { reviews } = await mcp.success('quanta_review_read', { document: request.document, review_id: review.id });
  assert.deepEqual(reviews, [{ review, submission: null }]);
}

async function preview(host, { id }, brighter) {
  const request = await waitFor(`MCP preview for ${id}`, () => host.requests.find(({ name, args }) => (
    name === previewTool && args.item_id === id
  )));
  assert.deepEqual(Object.keys(request.args).sort(), ['item_id', 'token']);
  const payload = success(request.reply);
  assert.equal(payload.item_id, id);
  assert.equal(payload.can_wipe, true);
  const images = request.reply.content.filter(block => block.type === 'image');
  assert.equal(images.length, 2);
  for (const image of images) assert.equal(image.mimeType, 'image/png');
  assert.notEqual(images[0].data, images[1].data);

  const candidate = host.frame.locator('#candidate-photo');
  await candidate.waitFor();
  await waitFor('both rendered photos to match the MCP images', () => candidate.evaluate(async (element, images) => {
    const read = image => {
      const canvas = document.createElement('canvas');
      canvas.width = 24;
      canvas.height = 16;
      const context = canvas.getContext('2d');
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      return context.getImageData(0, 0, canvas.width, canvas.height).data;
    };
    const actual = [document.querySelector('#baseline-photo'), element];
    if (!actual.every(image => image?.complete && image.naturalWidth > 0)) return null;
    const rendered = actual.map(read);
    const reference = await Promise.all(images.map(async ({ data, mimeType }) => {
      const photo = new Image();
      photo.src = `data:${mimeType};base64,${data}`;
      await photo.decode();
      return read(photo);
    }));
    if (!reference.every((pixels, index) => pixels.every((sample, offset) => sample === rendered[index][offset]))) return null;
    return rendered.map(samples => samples.reduce((sum, sample, index) => index % 4 === 3 ? sum : sum + sample, 0));
  }, images)).then(([baseline, revision]) => assert.equal(revision > baseline, brighter));
  return images;
}

async function screenshot(page, filename) {
  if (output) {
    await mkdir(output, { recursive: true });
    await page.screenshot({ path: join(output, filename), animations: 'disabled' });
  }
}

async function checkWordmark(frame, theme) {
  const logo = frame.getByRole('img', { name: 'Quanta', exact: true });
  assert.ok(await logo.isVisible(), 'The sandboxed app must display its logo');
  const background = await logo.evaluate(async element => {
    const background = getComputedStyle(element).backgroundImage;
    const image = new Image();
    image.src = background.slice(5, -2);
    await image.decode();
    return background;
  });
  const filename = theme === 'dark' ? 'Quanta-Wordmark-Dark.svg' : 'Quanta-Wordmark.svg';
  const expected = await readFile(new URL(`../../viewer/site/assets/${filename}`, import.meta.url), 'base64');
  assert.equal(background, `url("data:image/svg+xml;base64,${expected}")`);
}

async function desktopFlow(host, launch) {
  const { frame } = host;
  const body = success(launch);
  const { review } = body;
  const comments = ['Open up the shadows, please.', 'Keep the café’s warm tone.'];
  const revisionOptions = revisionLabels.map((label, index) => `${index + 1}. ${label}`);
  await host.show(launch);
  await waitFor('the app to initialize', async () => (await host.events()).some(({ method }) => method === 'ui/notifications/initialized'));
  const root = frame.locator('html');
  assert.equal(await root.getAttribute('data-theme'), 'light');
  await checkWordmark(frame, 'light');
  await host.sendFromSibling('ui/notifications/tool-result', { ...launch, structuredContent: {
    ...body, review: { ...review, title: 'Unexpected review' },
  } });
  await host.notify('ui/notifications/host-context-changed', { theme: 'dark' });
  await waitFor('a legitimate host theme change', async () => (await root.getAttribute('data-theme')) === 'dark');
  await checkWordmark(frame, 'dark');
  assert.notEqual(await frame.locator('body').evaluate(body => getComputedStyle(body).backgroundColor), 'rgb(255, 255, 255)');
  assert.equal(await frame.locator('#review-title').isVisible(), false, 'A sibling frame cannot launch a review');
  await host.notify('ui/notifications/host-context-changed', { theme: 'light' });
  await host.notify('ui/notifications/tool-result', launch);
  const retry = frame.locator('#preview-retry');
  await retry.waitFor();
  await retry.click();
  const [firstBaseline, firstCandidate] = await preview(host, review.items[0], true);
  assert.equal(await root.getAttribute('data-theme'), 'light');
  assert.equal(await frame.locator('#review-title').textContent(), review.title);
  assert.equal(await frame.locator('#project-name').textContent(), 'Espresso.quanta');
  assert.match(await frame.locator('#review-position').textContent(), /1\D+2/);
  assert.deepEqual(await frame.locator('#review-items option').allTextContents(), revisionOptions);
  assert.equal(await frame.locator('#candidate-label').textContent(), revisionLabels[0]);
  await screenshot(host.page, 'desktop-light.png');

  const comment = frame.locator('#review-comment');
  await comment.fill(comments[0]);
  const wipeButton = frame.getByRole('button', { name: 'Wipe', exact: true });
  await wipeButton.click();
  assert.equal(await wipeButton.getAttribute('aria-pressed'), 'true');
  assert.equal(await frame.locator('#photo-stage').getAttribute('data-view'), 'wipe');
  await screenshot(host.page, 'desktop-wipe.png');
  const wipe = frame.locator('#wipe');
  const split = Number(await wipe.inputValue());
  await wipe.press('ArrowRight');
  assert.ok(Number(await wipe.inputValue()) > split, 'Keyboard can move the split comparison');
  const zoom = frame.locator('#zoom-level');
  const fitted = await zoom.textContent();
  await frame.locator('#zoom-actual').click();
  assert.match(await zoom.textContent(), /1:1/);
  const actualSize = await frame.locator('#candidate-photo').evaluate(photo => {
    const rect = photo.getBoundingClientRect();
    return {
      actual: [rect.width * devicePixelRatio, rect.height * devicePixelRatio],
      natural: [photo.naturalWidth, photo.naturalHeight],
    };
  });
  assert.ok(actualSize.natural.every((pixels, axis) => Math.abs(pixels - actualSize.actual[axis]) <= 1),
    `Actual size should map each preview pixel to one display pixel: ${JSON.stringify(actualSize)}`);
  await frame.locator('#zoom-fit').click();
  await frame.locator('#zoom-in').click();
  assert.notEqual(await zoom.textContent(), fitted);
  await frame.locator('#zoom-fit').click();
  assert.equal(await zoom.textContent(), fitted);
  for (const [mode, baselineVisible] of [['Baseline', true], ['Revision', false]]) {
    await frame.getByRole('button', { name: mode, exact: true }).click();
    assert.equal(await frame.locator('#baseline-photo').isVisible(), baselineVisible);
    assert.equal(await frame.locator('#candidate-photo').isVisible(), !baselineVisible);
  }
  await frame.getByRole('button', { name: 'Side by side', exact: true }).click();
  const inspect = frame.locator('#inspect');
  await inspect.click();
  await frame.locator('html[data-display-mode="fullscreen"][data-inspecting]').waitFor();
  assert.equal(await comment.isVisible(), false);
  await inspect.press('Escape');
  await frame.locator('html[data-display-mode="inline"]:not([data-inspecting])').waitFor();
  assert.equal(await comment.isVisible(), true);

  const fallback = frame.getByRole('link', { name: 'Open in Studio' });
  assert.equal(await fallback.getAttribute('href'), body.url);
  await fallback.click();
  const openLink = await waitFor('the local Studio link to reach the host', async () => (
    (await host.events()).find(({ method }) => method === 'ui/open-link')
  ));
  assert.equal(openLink.params.url, body.url);

  await frame.locator('#review-next').press('Enter');
  const [secondBaseline, secondCandidate] = await preview(host, review.items[1], false);
  assert.equal(secondBaseline.data, firstCandidate.data);
  assert.notEqual(secondCandidate.data, firstBaseline.data);
  assert.match(await frame.locator('#review-position').textContent(), /2\D+2/);
  await comment.fill(comments[1]);
  await frame.locator('#review-previous').click();
  assert.equal(await comment.inputValue(), comments[0]);

  await host.show(launch);
  await waitFor('draft after reattaching the review app', async () => (await comment.inputValue()) === comments[0]);
  await frame.locator('#review-items').selectOption({ index: 1 });
  assert.equal(await comment.inputValue(), comments[1]);
  await frame.locator('#review-summary-open').click();
  const summary = frame.locator('#review-summary');
  await summary.waitFor();
  assert.deepEqual(await summary.getByRole('heading', { level: 3 }).allTextContents(), revisionOptions);
  const summaryText = await summary.textContent();
  for (const text of comments) assert.ok(summaryText.includes(text));
  await frame.locator('#review-submit').click();
  const saved = await waitFor('durable MCP App submission', () => host.requests.find(({ name }) => name === submitTool));
  const expected = review.items.map(({ id }, index) => ({ item_id: id, comment: comments[index] }));
  assert.deepEqual(Object.keys(saved.args).sort(), ['comments', 'token']);
  assert.deepEqual(saved.args.comments, expected);
  const { submission } = success(saved.reply);
  assert.equal(submission.project_id, body.project_id);
  assert.equal(submission.review_id, review.id);
  assert.deepEqual(submission.comments, expected);
  await waitFor('review feedback to reach the host context', async () => {
    const events = await host.events();
    const methods = events.map(({ method }) => method);
    assert.ok(methods.includes('ui/initialize') && methods.indexOf('ui/initialize') < methods.indexOf('ui/notifications/initialized'));
    assert.ok(methods.indexOf('ui/notifications/initialized') < methods.indexOf('tools/call'));
    const update = events.find(({ method }) => method === 'ui/update-model-context');
    if (!update) return false;
    assert.deepEqual(update.params.structuredContent.quanta_review_feedback, {
      project_id: body.project_id, review_id: review.id, comments: expected,
    });
    const feedback = JSON.stringify(update.params);
    for (const text of comments) assert.ok(feedback.includes(text));
    assert.ok(!feedback.includes(launch._meta[tokenKey]));
    assert.ok(!methods.includes('ui/message'), 'The app must leave sharing to an explicit action');
    return true;
  });
  const share = frame.locator('#share-feedback');
  await share.click();
  const draft = await waitFor('feedback draft in chat', async () => (await host.events()).find(({ method }) => method === 'ui/message'));
  assert.deepEqual(draft.params._meta['openai/message'], { target: 'active', send: false });
  assert.equal(draft.params.role, 'user');
  for (const text of comments) assert.ok(draft.params.content[0].text.includes(text));
  host.verify();
  return submission;
}

async function projectFlow(host, mcp) {
  const { frame } = host;
  await host.show(await mcp.call('quanta_studio', {}));
  const [chooser] = await Promise.all([
    host.page.waitForEvent('filechooser'),
    frame.getByRole('button', {name:'Upload photo', exact:true}).click(),
  ]);
  await chooser.setFiles(source);
  await frame.locator('#edit-brief').waitFor();
  await frame.locator('#edit-brief').fill('Lift the shadows in the cup and preserve the foam.');
  await frame.locator('#develop-brief').click();
  const sent = await waitFor('brief sent from the sidebar', async () => (await host.events()).find(e => e.method === 'ui/message' && e.params._meta?.['openai/message']?.send === true));
  assert.match(sent.params.content[0].text, /preserve the foam/);
  const projects = (await mcp.success('quanta_studio_project', {action:'list'})).projects;
  assert.equal(projects.length, 1);
  const id = projects[0].id;
  const state = await mcp.success('quanta_studio_project', {action:'state',id});
  assert.ok(sent.params.content[0].text.includes(JSON.stringify(state.document)));
  // Exercise the same MCP calls a host agent makes in response to the brief.
  const candidate = await mcp.success('quanta_apply', {
    document:state.document,base_revision:state.head,
    edits:[{action:'insert',node:{id:'lift',type:'exposure',version:1,params:{ev:0.5}}}],
  });
  await mcp.success('quanta_review_create', {document:state.document,title:'Lifted shadows',
    items:[{baseline_revision:state.head,candidate_revision:candidate.revision.id}]});
  await frame.locator('#candidate-photo').waitFor();
  await frame.locator('#review-comment').fill('Keep the lighter shadows.');
  await frame.locator('#review-summary-open').click();
  await frame.locator('#review-submit').click();
  await frame.locator('#review-recorded-comment').waitFor();
  await frame.locator('#approve-revision').click();
  await waitFor('candidate saved from sidebar', async () => (await frame.locator('#decision-heading').innerText()) === 'Saved version');
  assert.equal((await mcp.success('quanta_open',{document:state.document})).head,candidate.revision.id);
  await frame.locator('#export-revision').click();
  await screenshot(host.page, 'export-mobile-light.png');
  await frame.locator('#export-format').selectOption('png');
  await frame.locator('#export-create').click();
  await frame.locator('#delivery').waitFor();
  const path = await frame.locator('#delivery-path').textContent();
  const native = await readFile(path);
  assert.equal(native.readUInt32BE(16),state.width);
  assert.equal(native.readUInt32BE(20),state.height);
  await frame.locator('#delivery-download').click();
  await frame.locator('#delivery-link').waitFor();
  assert.match(await frame.locator('#delivery-link').getAttribute('href'), /^blob:/);
  const downloaded = host.requests.filter(r => r.args.action === 'download').map(r => Buffer.from(r.reply.structuredContent.data,'base64'));
  assert.deepEqual(Buffer.concat(downloaded),native);
  await frame.locator('#export-format').selectOption('jpeg');
  assert.ok(await frame.locator('#delivery').isHidden(), 'Changing the format clears the previous export');
  assert.equal(await frame.locator('#delivery-link').getAttribute('href'), null);
  await frame.locator('#export-close').click();
  await frame.locator('#studio-back').click();
  await frame.locator('#quick-adjust summary').click();
  await frame.locator('#adjust-photo').click();
  await frame.locator('#candidate-photo').waitFor();
  assert.ok(await frame.locator('#project-decision').isVisible());
  host.verify();
}

async function mobileFlow(host, reopen, submission) {
  const { frame } = host;
  await host.show(reopen);
  await preview(host, success(reopen).review.items[0], true);
  await frame.locator('#review-recorded-comment').waitFor();
  await waitFor('submitted comment to display on reopening', async () => {
    const recorded = await frame.locator('#review-recorded-comment').textContent();
    return recorded?.includes(submission.comments[0].comment);
  });
  assert.equal(await frame.locator('#review-submit').isVisible(), false);
  const display = await frame.locator('body').evaluate(element => ({
    width: element.ownerDocument.documentElement.scrollWidth,
    viewport: element.ownerDocument.documentElement.clientWidth,
    scheme: getComputedStyle(element).colorScheme,
  }));
  assert.ok(display.width <= display.viewport, `Mobile content overflows: ${JSON.stringify(display)}`);
  assert.equal(display.scheme, 'dark');
  assert.equal(await frame.locator('html').getAttribute('data-theme'), 'dark');
  await screenshot(host.page, 'mobile-dark.png');
  host.verify();
}

const temp = await mkdtemp(join(tmpdir(), 'quanta-mcp-app-'));
const document = join(temp, 'Espresso.quanta');
let mcp;
let browser;
let sandbox;
try {
  mcp = await startMcp(binary, { extensions: { [uiExtension]: { mimeTypes: [mimeType] } } }, { XDG_CONFIG_HOME: temp, XDG_STATE_HOME: temp, QUANTA_STUDIO_DIR: join(temp, "Studio"), QUANTA_STUDIO_HISTORY: "1" });
  const html = await discoverApp(mcp);
  const search = await mcp.success('quanta_workflow_search', {query:'foliage'});
  assert.ok(search.items.length);
  const recipe = await mcp.result('resources/read', {uri:search.items[0].uri});
  assert.equal(JSON.parse(recipe.contents[0].text).recipes.length, 1);
  assert.equal((await mcp.success('quanta_preferences', {})).values.comparison, 'Side by side');
  assert.equal((await mcp.success('quanta_preferences_update', {set:{comparison:'Revision'}})).values.comparison, 'Revision');
  assert.equal((await mcp.success('quanta_preferences', {})).values.comparison, 'Revision');
  assert.ok((await mcp.call('quanta_preferences_update', {set:{comparison:'broken'}})).isError);
  await mcp.success('quanta_preferences_update', {set:{comparison:'Side by side'}});
  const { head, request } = await stageReview(mcp, document);
  const launch = await mcp.call('quanta_review_create', request);
  checkFallback(launch, document);
  await checkPrivateTools(mcp, request, launch);

  sandbox = await serveReviewApp(html);
  browser = await launchBrowser(process.env.QUANTA_MCP_APP_BROWSER ?? 'chromium');
  await checkStudioHandoff(sandbox, browser, mcp, launch, document);
  const studio = await sandbox.open(browser, mcp, {theme:'dark', viewport:{width:375,height:812}});
  try {
    await studio.show(await mcp.call('quanta_studio', {}));
    const {frame} = studio;
    await frame.locator('#studio').waitFor();
    await studio.notify('ui/notifications/host-context-changed', {'openai/deepLink':{url:'/workflows/refine_detail'}});
    await waitFor('deep-linked photographic workflow', async () => (await frame.locator('#workflow-choice').inputValue()).endsWith('/refine_detail'));
    await frame.locator('#workflow-draft').click();
    await waitFor('editable draft', async () => (await studio.events()).some(e => e.method === 'ui/message' && e.params._meta['openai/message'].send === false));
    assert.ok(await frame.locator('html').evaluate(el => el.scrollWidth <= el.clientWidth));
    await screenshot(studio.page, 'studio-mobile-dark.png');
    await frame.locator('#studio-reviews button').first().click();
    await frame.locator('#candidate-photo').waitFor();
    await frame.locator('#studio-back').click();
    await frame.locator('#studio').waitFor();
    const file = {name:'Coast.quantabrief',resourceUri:'host-resource://coast'};
    await studio.show(await mcp.call('quanta_photo', {file}));
    await frame.locator('#brief-panel').waitFor();
    await frame.locator('#brief-text').fill('Keep the foam neutral.');
    await frame.locator('#save-brief').click();
    await waitFor('versioned brief write', async () => (await studio.events()).some(e => e.method === 'openai/resources/write' && e.params.ifMatch === 'v1' && e.params.uri === file.resourceUri));
    studio.verify();
  } finally { await studio.close(); }
  const projectHost = await sandbox.open(browser, mcp, {theme:'light', viewport:{width:390,height:844}});
  try { await projectFlow(projectHost,mcp); } finally { await projectHost.close(); }
  const fileHost = await sandbox.open(browser, mcp, {
    theme: 'light', viewport: { width: 320, height: 640 }, openedPhoto: { path: source, blob: await readFile(source, 'base64') },
  });
  try {
    const file = { name: 'espresso-saucer.png', resourceUri: 'host-resource://espresso' };
    await fileHost.show(await mcp.call('quanta_photo', { file }));
    await fileHost.frame.locator('#studio-photo:visible').waitFor();
    const importButton = fileHost.frame.getByRole('button', { name: 'Edit this photo' });
    await importButton.click();
    await fileHost.frame.locator('#edit-brief:enabled').waitFor();
    assert.equal(await fileHost.frame.locator('#studio-title').textContent(), 'Saved photograph');
    await screenshot(fileHost.page, 'file-project-light.png');
    fileHost.verify();
  } finally { await fileHost.close(); }
  const desktop = await sandbox.open(browser, mcp, {
    theme: 'light', viewport: { width: 1120, height: 760 }, failFirstPreview: true, spoofFirstLaunch: true,
  });
  let submission;
  try {
    submission = await desktopFlow(desktop, launch);
  } finally {
    await desktop.close();
  }
  const { review } = success(launch);
  const read = { document, review_id: review.id };
  const { reviews } = await mcp.success('quanta_review_read', read);
  assert.deepEqual(reviews, [{ review, submission }]);
  const waited = await mcp.success('quanta_review_wait', { ...read, timeout_ms: 0 });
  assert.deepEqual(waited.submission, submission);
  const repeat = await mcp.success(submitTool, {
    token: launch._meta[tokenKey], comments: submission.comments.map(note => ({ ...note, comment: 'Second submit' })),
  });
  assert.deepEqual(repeat.submission, submission, 'A retry must preserve the durable feedback');
  assert.equal((await mcp.success('quanta_open', { document })).head, head, 'Reviewing must preserve the saved head');
  await mcp.close();
  mcp = undefined;

  const legacy = await startMcp(binary, {}, { XDG_STATE_HOME: temp, QUANTA_STUDIO_DIR: join(temp, "Studio"), QUANTA_STUDIO_HISTORY: "1" });
  try {
    toolError(await legacy.call(previewTool, { token: launch._meta[tokenKey], item_id: review.items[0].id }), 'review_session_expired');
    const restored = await legacy.call('quanta_review_resume', {project:success(launch).project_id, id:review.id});
    assert.deepEqual(restored._meta[submissionKey], submission);
    assert.notEqual(restored._meta[tokenKey], launch._meta[tokenKey]);
    const legacyLaunch = await legacy.call('quanta_review_create', { ...request, title: 'Legacy viewer fallback' });
    checkFallback(legacyLaunch, document);
    const reopened = await legacy.call(appOpenTool, read);
    assert.deepEqual(success(reopened), success(launch));
    assert.deepEqual(reopened._meta[submissionKey], submission);
    const mobile = await sandbox.open(browser, legacy, { theme: 'dark', viewport: { width: 390, height: 844 }, mobile: true });
    try {
      await mobileFlow(mobile, reopened, submission);
    } finally {
      await mobile.close();
    }
  } finally {
    await legacy.close();
  }
  console.log('Quanta MCP App review passed in the browser and over stdio');
} finally {
  await browser?.close();
  sandbox?.close();
  await mcp?.close();
  await rm(temp, { recursive: true, force: true });
}
