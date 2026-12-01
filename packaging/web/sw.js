// The service worker of the browser version (packaging/web/build.sh fills in
// the version, the build and the page's files).
//
// * The page's files are kept in a cache named after the build, so the page
//   starts offline and as an installed app (PWA).
// * A new build on the server (sw.js differs) installs beside the running one
//   and waits; the page shows a notice and sends "activate" when the user
//   agrees, then reloads (glue.js).
// * Other files of the site (ROM images under data/, site.toml, the manifest,
//   which the site may edit) come from the server, with the last copy kept for
//   when it cannot be reached.

const VERSION = '@VERSION@';
const CACHE = 'emu-page-@BUILD@';
const FILES = [@FILES@];
const DATA = 'emu-data';

self.addEventListener('install', (e) => {
    e.waitUntil(caches.open(CACHE).then((c) => c.addAll(FILES.map((f) => new Request(f, { cache: 'reload' })))));
});

self.addEventListener('activate', (e) => {
    e.waitUntil((async () => {
        for (const k of await caches.keys()) {
            if (k.startsWith('emu-page-') && k !== CACHE) await caches.delete(k);
        }
        await self.clients.claim();
    })());
});

self.addEventListener('message', (e) => {
    if (e.data === 'version' && e.ports[0]) e.ports[0].postMessage(VERSION);
    if (e.data === 'activate') self.skipWaiting();
});

self.addEventListener('fetch', (e) => {
    const req = e.request;
    if (req.method !== 'GET' || new URL(req.url).origin !== self.location.origin) return;
    e.respondWith((async () => {
        const page = await caches.open(CACHE);
        const hit = await page.match(req, { ignoreSearch: true });
        if (hit) return hit;
        const data = await caches.open(DATA);
        try {
            const r = await fetch(req);
            if (r.ok) await data.put(req, r.clone());
            return r;
        } catch (err) {
            const kept = await data.match(req, { ignoreSearch: true });
            if (kept) return kept;
            throw err;
        }
    })());
});
