import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { createInterface } from 'node:readline';

const previewTool = 'quanta_review_app_preview';
const submitTool = 'quanta_review_app_submit';
export const privateTools = [previewTool, submitTool, 'quanta_review_resume', 'quanta_studio', 'quanta_opened_file', 'quanta_studio_project'];

export async function startMcp(binary, capabilities = {}, env = {}) {
  const child = spawn(binary, [], { env: { ...process.env, ...env }, stdio: ['pipe', 'pipe', 'pipe'] });
  const pending = new Map();
  let nextId = 0;
  let stderr = '';
  let fatal;
  child.stderr.setEncoding('utf8').on('data', chunk => { stderr += chunk; });
  function fail(error) {
    fatal = error;
    for (const request of pending.values()) request.reject(error);
  }
  child.on('error', fail);
  child.stdin.on('error', fail);
  child.on('close', code => fail(new Error(`quanta-mcp closed (${code})\n${stderr}`)));
  createInterface({ input: child.stdout }).on('line', line => {
    try {
      const reply = JSON.parse(line);
      pending.get(reply.id)?.resolve(reply);
    } catch (error) {
      fail(error);
    }
  });

  function send(message) {
    child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
  }
  async function request(method, params = {}) {
    if (fatal) throw fatal;
    const id = ++nextId;
    const reply = Promise.withResolvers();
    pending.set(id, reply);
    const timer = setTimeout(() => reply.reject(new Error(`No stdio reply for ${method}\n${stderr}`)), 30_000);
    try {
      send({ id, method, params });
      return await reply.promise;
    } finally {
      clearTimeout(timer);
      pending.delete(id);
    }
  }
  async function result(method, params) {
    const reply = await request(method, params);
    assert.equal(reply.error, undefined, JSON.stringify(reply.error));
    return reply.result;
  }
  async function close() {
    if (child.exitCode === null && child.signalCode === null) {
      const closed = new Promise(resolve => child.once('close', resolve));
      child.kill();
      await closed;
    }
  }
  try {
    const initialize = await result('initialize', {
      protocolVersion: '2025-06-18', capabilities,
      clientInfo: { name: 'quanta-mcp-app-test', version: '1' },
    });
    assert.equal(initialize.serverInfo.name, 'quanta-mcp');
    send({ method: 'notifications/initialized' });
    const call = (name, args) => result('tools/call', { name, arguments: args });
    async function success(name, args) {
      const reply = await call(name, args);
      assert.ok(!reply.isError, JSON.stringify(reply.structuredContent));
      return reply.structuredContent;
    }
    return { initialize, request, result, call, success, close };
  } catch (error) {
    await close();
    throw error;
  }
}

async function serve(body, headers = {}) {
  const server = createServer((request, response) => {
    if (request.method !== 'GET' || request.url !== '/') {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', ...headers }).end(body);
  }).listen(0, '127.0.0.1');
  await once(server, 'listening');
  return { origin: `http://127.0.0.1:${server.address().port}`, close: () => server.close() };
}

export async function serveReviewApp(html) {
  const app = await serve(html, {
    'Content-Security-Policy': "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src blob: data:; base-uri 'none'; form-action 'none'",
  });
  const host = await serve('<!doctype html><title>Quanta MCP App test host</title><style>html,body{margin:0}iframe{display:block;width:100%;height:100dvh;border:0}</style>');
  async function open(browser, mcp, { theme, viewport, mobile = false, failFirstPreview = false, spoofFirstLaunch = false, openedPhoto }) {
    const context = await browser.newContext({ viewport, deviceScaleFactor: 2, colorScheme: theme, hasTouch: mobile });
    const unexpectedRequests = [];
    const errors = [];
    const requests = [];
    await context.route('**/*', route => {
      const url = route.request().url();
      if (url === `${host.origin}/` || url === `${app.origin}/`) return route.continue();
      unexpectedRequests.push(url);
      return route.abort();
    });
    const page = await context.newPage();
    page.setDefaultTimeout(15_000);
    page.on('pageerror', error => errors.push(error.message));
    await page.exposeBinding('callQuanta', async ({ frame }, request) => {
      assert.equal(frame, page.mainFrame(), 'The MCP bridge is private to the test host');
      const { name, arguments: args } = request;
      assert.ok(privateTools.includes(name), `Disallowed iframe tool ${name}`);
      if (failFirstPreview && name === previewTool) {
        failFirstPreview = false;
        return { isError: true, content: [{ type: 'text', text: 'Preview temporarily unavailable' }],
          structuredContent: { error: { code: 'test_unavailable', message: 'Preview temporarily unavailable' } } };
      }
      const reply = openedPhoto && args.action === 'import_file'
        ? await mcp.result('tools/call', { name, arguments: args, _meta: { 'openai/resource': { path: openedPhoto.path } } })
        : await mcp.call(name, args);
      requests.push({ name, args, reply });
      return reply;
    });
    await page.addInitScript(({ appOrigin, privateTools, theme, viewport, spoofFirstLaunch, photoBlob }) => {
      if (window.parent !== window) return;
      let iframe;
      let toolResult;
      let brief = { text: 'Preserve the highlights.', etag: 'v1' };
      const events = [];
      const hostContext = {
        theme, displayMode: 'inline', availableDisplayModes: ['inline', 'fullscreen'],
        containerDimensions: { maxHeight: viewport.height },
        safeAreaInsets: { top: 0, right: 0, bottom: 0, left: 0 },
        styles: { variables: { '--color-background-primary': theme === 'dark' ? '#171717' : '#ffffff' } },
      };
      const dispatch = (target, message) => target.postMessage({ jsonrpc: '2.0', ...message }, appOrigin);
      window.quantaTestHost = {
        open(result) {
          toolResult = result;
          iframe?.remove();
          iframe = document.createElement('iframe');
          iframe.id = 'review-app';
          iframe.setAttribute('sandbox', 'allow-scripts allow-same-origin');
          iframe.src = appOrigin + '/';
          document.body.append(iframe);
        },
        notify(method, params) {
          dispatch(iframe.contentWindow, { method, params });
        },
        events,
      };
      window.addEventListener('message', async ({ data, origin, source }) => {
        if (source !== iframe?.contentWindow || origin !== appOrigin || data?.jsonrpc !== '2.0') return;
        const { method, params, id } = data;
        events.push({ method, ...(method === 'tools/call' ? {} : { params }) });
        let result;
        try {
          switch (method) {
            case 'ui/initialize':
              result = {
                protocolVersion: '2026-01-26', hostInfo: { name: 'quanta-test-host', version: '1' },
                hostCapabilities: {
                  serverTools: {}, openLinks: {},
                  updateModelContext: { text: {}, structuredContent: {} },
                  message: { text: {} }, experimental: { 'openai/message': {}, 'openai/resource': {}, 'openai/files': {} },
                },
                hostContext,
              };
              break;
            case 'ui/notifications/initialized':
              dispatch(source, { method: 'ui/notifications/tool-input', params: { arguments: {} } });
              if (spoofFirstLaunch) spoofFirstLaunch = false;
              else dispatch(source, { method: 'ui/notifications/tool-result', params: toolResult });
              break;
            case 'tools/call':
              if (!privateTools.includes(params.name)) throw new Error(`App-only tool required: ${params.name}`);
              result = await window.callQuanta(params);
              break;
            case 'resources/read':
              if (photoBlob && params._meta?.['openai/resource']?.representation === 'blob') {
                result = { contents: [{ uri: params.uri, blob: photoBlob }] };
                break;
              }
              result = { contents: [{ uri: params.uri, text: brief.text, _meta: { 'openai/resource': { writable: true, etag: brief.etag } } }] };
              break;
            case 'resources/subscribe':
            case 'resources/unsubscribe':
              result = {};
              break;
            case 'openai/resources/write':
              if (brief.etag !== params.ifMatch) result = { outcome: 'conflict' };
              else {
                brief = { text: params.text, etag: brief.etag + '+' };
                result = { outcome: 'saved', etag: brief.etag };
              }
              break;
            case 'ui/request-display-mode':
              if (!hostContext.availableDisplayModes.includes(params.mode)) throw new Error(`Unsupported display mode ${params.mode}`);
              hostContext.displayMode = params.mode;
              result = { mode: params.mode };
              break;
            case 'ui/notifications/size-changed':
            case 'ui/update-model-context':
            case 'ui/message':
            case 'ui/open-link':
              result = {};
              break;
            default:
              throw new Error(`Unexpected app method ${method}`);
          }
          if (id !== undefined) dispatch(source, { id, result });
        } catch ({ message }) {
          if (id !== undefined) dispatch(source, { id, error: { code: -32603, message } });
        }
      });
    }, { appOrigin: app.origin, privateTools, theme, viewport, spoofFirstLaunch, photoBlob: openedPhoto?.blob });
    await page.goto(host.origin);
    const show = result => page.evaluate(result => window.quantaTestHost.open(result), result);
    const frame = page.frameLocator('#review-app');
    const events = () => page.evaluate(() => window.quantaTestHost.events);
    const notify = (method, params) => page.evaluate(({ method, params }) => window.quantaTestHost.notify(method, params), { method, params });
    async function sendFromSibling(method, params) {
      await page.evaluate(() => {
        const sibling = document.createElement('iframe');
        sibling.id = 'sibling';
        sibling.src = location.href;
        sibling.hidden = true;
        document.body.append(sibling);
      });
      await page.frameLocator('#sibling').locator('body').evaluate((_, { appOrigin, method, params }) => {
        window.parent.document.querySelector('#review-app').contentWindow.postMessage({ jsonrpc: '2.0', method, params }, appOrigin);
      }, { appOrigin: app.origin, method, params });
    }
    function verify() {
      assert.deepEqual(unexpectedRequests, [], 'The sandbox app must be self-contained');
      assert.deepEqual(errors, [], 'The sandbox app must run without page errors');
    }
    return { page, frame, show, events, notify, sendFromSibling, requests, verify, close: () => context.close() };
  }
  return { open, close: () => { host.close(); app.close(); } };
}
