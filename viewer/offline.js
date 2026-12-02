const version = new URL(self.location.href).searchParams.get('build');
const cacheName = `quanta-shell-${self.registration.scope}-${version}`;
const shell = [
  './', './index.html', './styles.css', './app.js', './author.js', './project-archive.js',
  './review.js', './review-link.js', './review-session.js', './remove-author.js', './storage.js',
  './render-client.js', './worker.js', './version.json', './wasm/quanta_wasm.js', './wasm/quanta_wasm_bg.wasm',
].map((path) => new URL(path, self.registration.scope).href);

self.addEventListener('install', (event) => {
  event.waitUntil(caches.open(cacheName).then((cache) => cache.addAll(shell.map((url) => new Request(url, { cache: 'reload' })))));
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
  if (!shell.includes(url.href)) return;
  event.respondWith((async () => {
    const cache = await caches.open(cacheName);
    return await cache.match(url.href) ?? fetch(event.request);
  })());
});
