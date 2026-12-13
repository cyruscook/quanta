import assert from 'node:assert/strict';

const staticPaths = new Set([
  '', 'index.html', 'docs/', 'docs/index.html', 'viewer/', 'viewer/index.html', 'version.json', 'render-client.js',
  'offline.js', 'AGENT.md', 'THIRD-PARTY.html', 'rawler-LGPL-2.1.txt', 'lensfun-calibration-CC-BY-SA-3.0.txt',
  'models/LICENSE',
  'wasm/quanta_wasm.js', 'wasm/quanta_wasm_bg.wasm',
]);
const builtAsset = /^(?:(?:worker|model-runtime)-[\w-]+\.js|assets\/[\w.-]+\.(?:m?js|css|avif|jpe?g|png|svg|webp|woff2?)|models\/[\w.-]+\.(?:html|m?js|json|wasm|txt))$/;

export function siteAsset(path, search) {
  if (search) {
    if (path === 'version.json') return ['?probe', '?verify-network-is-offline'].includes(search);
    return path === 'offline.js' && /^\?build=[0-9a-f]{40}$/.test(search);
  }
  return staticPaths.has(path) || builtAsset.test(path);
}

export function checkSiteRequest(request, siteUrl) {
  const url = new URL(request.url);
  // Edge opens its internal downloads UI after a successful image export.
  if (['data:', 'blob:', 'edge:'].includes(url.protocol)) return;
  assert.equal(request.method, 'GET');
  assert.equal(request.hasBody, false);
  const site = new URL(siteUrl);
  assert.equal(url.origin, site.origin, `Unexpected network destination ${request.url}`);
  assert.ok(url.pathname.startsWith(site.pathname), `Request escaped the offline archive project path: ${request.url}`);
  const path = url.pathname.slice(site.pathname.length);
  assert.ok(siteAsset(path, url.search), `Unexpected static asset ${request.url}`);
}
