import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { extname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { chromium, firefox, webkit } from 'playwright';
import { checkSiteRequest, siteAsset } from './site-traffic.mjs';

const types = {
  '.html': 'text/html', '.mjs': 'text/javascript', '.js': 'text/javascript', '.css': 'text/css',
  '.json': 'application/json', '.wasm': 'application/wasm', '.txt': 'text/plain', '.svg': 'image/svg+xml',
  '.md': 'text/plain',
  '.avif': 'image/avif', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.png': 'image/png',
  '.webp': 'image/webp', '.woff': 'font/woff', '.woff2': 'font/woff2',
};
const projectPath = '/quanta/';
const engines = {
  chromium: [chromium, process.env.QUANTA_CHROMIUM_EXECUTABLE],
  chrome: [chromium, process.env.QUANTA_CHROME_EXECUTABLE, 'chrome'],
  edge: [chromium, process.env.QUANTA_EDGE_EXECUTABLE, 'msedge'],
  firefox: [firefox], webkit: [webkit],
};
export const browsers = (process.env.QUANTA_VIEWER_BROWSERS ?? 'chromium,firefox,webkit').split(',');

export async function launchBrowser(name) {
  assert.ok(engines[name], `Unknown browser ${name}`);
  const [engine, executablePath, channel] = engines[name];
  return engine.launch({ executablePath, channel: executablePath ? undefined : channel });
}

export async function serveViewer(site, { onRequest } = {}) {
  let serving = true;
  const server = createServer(async (request, response) => {
    if (!serving) {
      request.socket.destroy();
      return;
    }
    try {
      const url = new URL(request.url, 'http://localhost');
      onRequest?.();
      const stem = url.pathname.slice(projectPath.length);
      if (request.method !== 'GET' || !url.pathname.startsWith(projectPath) || !siteAsset(stem, url.search)) {
        response.writeHead(400).end();
        return;
      }
      const file = join(site, url.pathname.endsWith('/') ? stem + 'index.html' : stem);
      response.writeHead(200, { 'Content-Type': types[extname(file)] ?? 'application/octet-stream' }).end(await readFile(file));
    } catch {
      response.writeHead(404).end();
    }
  }).listen(0, '127.0.0.1');
  await once(server, 'listening');
  const siteUrl = `http://127.0.0.1:${server.address().port}${projectPath}`;
  const url = new URL('viewer/', siteUrl).href;
  return { server, siteUrl, url, setServing: (available) => { serving = available; } };
}

export async function callBrowser(page, command, request, attachments = {}) {
  return page.evaluate(({ command, request, attachments }) => {
    const port = window.quanta.connect();
    const files = Object.fromEntries(Object.entries(attachments).map(([key, { name, bytes }]) => [key,
      new File([new Uint8Array(bytes)], name),
    ]));
    return new Promise((resolve, reject) => {
      const progress = [];
      const timeout = setTimeout(() => { port.close(); reject(new Error(`No reply for browser command ${command}`)); }, 240_000);
      port.onmessage = async ({ data }) => {
        if (data.type === 'progress') {
          progress.push(data);
          return;
        }
        clearTimeout(timeout);
        try {
          for (const [key, file] of Object.entries(data.files ?? {})) {
            const bytes = new Uint8Array(await crypto.subtle.digest('SHA-256', await file.arrayBuffer()));
            data.files[key] = { size: file.size, digest: [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join('') };
          }
          resolve({ ...data, progress });
        } catch (error) {
          reject(error);
        } finally {
          port.postMessage({ id: 'close', type: 'close' });
          port.close();
        }
      };
      port.postMessage({ id: 'test', version: 3, command, request, files });
    });
  }, { command, request, attachments });
}

export async function browserResult(page, command, request) {
  const reply = await callBrowser(page, command, request);
  assert.equal(reply.type, 'result', JSON.stringify(reply.error));
  return reply.result;
}

export async function pickFiles(page, selector, files) {
  const chosen = page.waitForEvent('filechooser');
  await page.locator(selector).click();
  await (await chosen).setFiles(files);
}

export async function waitManaged(page) {
  await page.waitForFunction(() => document.querySelector('#project-mode').textContent === 'Browser project');
}

export function assertLocalRequests(requests, viewerUrl) {
  const siteUrl = new URL('../', viewerUrl);
  for (const [method, destination, body] of requests) {
    checkSiteRequest({ method, url: destination, hasBody: body !== null }, siteUrl);
  }
}

export async function callMcp(binary, command, request, env = process.env) {
  const child = spawn(binary, [], { env, stdio: ['pipe', 'pipe', 'pipe'] });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const send = (message) => child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
  const next = async () => JSON.parse((await lines.next()).value);
  try {
    send({ id: 1, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {},
      clientInfo: { name: 'browser-authoring', version: '1' } } });
    assert.equal((await next()).result.serverInfo.name, 'quanta-mcp');
    send({ method: 'notifications/initialized' });
    send({ id: 2, method: 'tools/list' });
    assert.ok((await next()).result.tools.some(({ name }) => name === `quanta_${command}`));
    send({ id: 3, method: 'tools/call', params: { name: `quanta_${command}`, arguments: request } });
    const { result } = await next();
    assert.ok(!result.isError, JSON.stringify(result.structuredContent));
    return result.structuredContent;
  } finally {
    child.kill();
  }
}
