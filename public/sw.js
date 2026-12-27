// Network first. Never cache authenticated HTML, the catalog, or API responses.
const name = 'lumo-static-v1';
const offline = '/offline.html';
self.addEventListener('install', (event) =>
  event.waitUntil(caches.open(name).then((cache) => cache.addAll([offline, '/fold-dark.svg']))),
);
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));
self.addEventListener('fetch', (event) => {
  const r = event.request;
  if (new URL(r.url).origin !== self.location.origin || r.method !== 'GET') return;
  if (r.mode === 'navigate' && new URL(r.url).pathname === '/') {
    event.respondWith(fetch(r).catch(() => caches.match(offline)));
  } else if (new URL(r.url).pathname === '/fold-dark.svg') {
    event.respondWith(fetch(r).catch(() => caches.match('/fold-dark.svg')));
  }
});
