const version = new URL(self.location.href).searchParams.get('build');
const cacheName = `quanta-shell-${self.registration.scope}-${version}`;
const shell = [
  './', './index.html', './styles.css', './app.js', './author.js', './project-archive.js',
  './review.js', './review-link.js', './review-session.js', './remove-author.js', './storage.js',
  './render-client.js', './worker.js', './model-packs.js', './model-runtime.js', './models/runtime.json',
  './THIRD-PARTY.html', './rawler-LGPL-2.1.txt', './lensfun-calibration-CC-BY-SA-3.0.txt',
  './version.json', './wasm/quanta_wasm.js', './wasm/quanta_wasm_bg.wasm',
].map((path) => new URL(path, self.registration.scope).href);

self.addEventListener('install', (event) => {
  event.waitUntil((async () => {
    const cache = await caches.open(cacheName);
    await cache.addAll(shell.map((url) => new Request(url, { cache: 'reload' })));
    const { runtime } = await (await cache.match(new URL('./models/runtime.json', self.registration.scope))).json();
    if (runtime) {
      for (const [name, expected] of Object.entries(runtime.digests)) {
        const url = new URL(`./models/${name}`, self.registration.scope);
        const response = await fetch(url, { cache: 'reload' });
        if (!response.ok) throw new Error(`Model runtime asset unavailable: ${name}`);
        const bytes = await response.clone().arrayBuffer();
        const checksum = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
        const observed = Array.from(checksum, (byte) => byte.toString(16).padStart(2, '0')).join('');
        if (observed !== expected) throw new Error(`Model runtime asset damaged: ${name}`);
        await cache.put(url, response);
      }
    }
  })());
});

self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    const prefix = `quanta-shell-${self.registration.scope}-`;
    for (const name of await caches.keys()) {
      if (name.startsWith(prefix) && name !== cacheName) await caches.delete(name);
    }
    await self.clients.claim();
  })());
});

self.addEventListener('fetch', (event) => {
  if (event.request.method !== 'GET') return;
  const url = new URL(event.request.url);
  if (event.request.mode === 'navigate') url.search = '';
  const modelRuntime = new URL('./models/', self.registration.scope);
  const bundledRuntime = url.href.startsWith(modelRuntime.href) && /^ort[\w.-]+\.(?:mjs|wasm)$/u.test(url.href.slice(modelRuntime.href.length));
  if (!shell.includes(url.href) && !bundledRuntime) return;
  event.respondWith((async () => {
    const cache = await caches.open(cacheName);
    return await cache.match(url.href) ?? fetch(event.request);
  })());
});
