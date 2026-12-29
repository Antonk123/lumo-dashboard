import Fastify from 'fastify';
import { registerApi } from './api.mjs';
import { applyRestore, validSettings } from './backup.mjs';
import { readdir, statfs } from 'node:fs/promises';
import { extname } from 'node:path';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { promisify } from 'node:util';
import zlib, { brotliCompress, gzip as gzipCompress } from 'node:zlib';

const asset = (name) => readFile(new URL(name, import.meta.url), 'utf8');
const { version } = JSON.parse(await asset('package.json'));
const escape = (s) =>
  s.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');

async function settings(dir, label) {
  await mkdir(dir, { recursive: true });
  const file = join(dir, 'settings.json');
  try {
    await writeFile(file, JSON.stringify({ label }) + '\n', { flag: 'wx', mode: 0o600 });
  } catch (e) {
    if (e.code !== 'EEXIST') throw e;
  }
  const data = JSON.parse(await readFile(file, 'utf8'));
  if (!validSettings(data)) {
    throw new Error('Invalid display label; existing data left untouched');
  }
  return data;
}

export async function createApp(directory, revision, initialLabel = 'My dashboard') {
  // Before anything opens the database or seeds a file.
  const restored = applyRestore(directory);
  if (restored)
    console.log(`Restored the backup from ${restored.createdAt}. The replaced data is in ${restored.previous}.`);
  const { label } = await settings(directory, initialLabel);
  const root = new URL('./dist/', import.meta.url);
  const html = (await asset('./dist/index.html')).replace(
    '</head>',
    () =>
      `<meta name="application-name" content="${escape(label)}"><meta name="version" content="${escape(version)}"></head>`,
  );
  const app = Fastify({ bodyLimit: 256 * 1024, logger: false, requestTimeout: 20000 });
  app.addHook('onRequest', async (request, reply) => {
    reply.header('Cache-Control', 'no-store');
    reply.header('X-Content-Type-Options', 'nosniff');
    reply.header('Referrer-Policy', 'no-referrer');
    reply.header(
      'Content-Security-Policy',
      "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'self'",
    );
  });
  app.get('/', async (_, reply) => reply.type('text/html').send(html));
  app.post('/', async (_, reply) => reply.header('Allow', 'GET, HEAD').code(405).send());
  app.get('/healthz', async () => ({ status: 'ok', version, revision }));
  const types = {
    '.png': 'image/png',
    '.webp': 'image/webp',
    '.svg': 'image/svg+xml',
    '.css': 'text/css',
    '.woff2': 'font/woff2',
    '.webmanifest': 'application/manifest+json',
    '.js': 'text/javascript',
    '.txt': 'text/plain',
    '.html': 'text/html',
  };
  const compressible = new Set(['.js', '.css', '.svg', '.webmanifest', '.txt', '.html']);
  const brotli = (bytes) =>
    promisify(brotliCompress)(bytes, {
      params: {
        // Near the best ratio at a small fraction of the time of the top level.
        [zlib.constants.BROTLI_PARAM_QUALITY]: 9,
        [zlib.constants.BROTLI_PARAM_SIZE_HINT]: bytes.length,
      },
    });
  const gzip = (bytes) => promisify(gzipCompress)(bytes, { level: 9 });
  // Register exact build outputs; never interpret a request path as a filename.
  for (const file of await readdir(root, { recursive: true, withFileTypes: true })) {
    if (!file.isFile()) continue;
    const path = file.parentPath.endsWith('/assets') ? 'assets/' + file.name : file.name;
    const type = types[extname(path)];
    if (!type || path === 'index.html') continue;
    const bytes = await readFile(new URL(path, root));
    // Text outputs are compressed once, on first use, and kept in memory.
    const packed = compressible.has(extname(path)) && bytes.length > 1024 ? {} : null;
    app.get('/' + path, async (request, reply) => {
      reply.header(
        'Cache-Control',
        path.startsWith('assets/') ? 'public, max-age=31536000, immutable' : 'no-cache',
      );
      reply.type(type);
      if (!packed) return reply.send(bytes);
      reply.header('Vary', 'Accept-Encoding');
      const accepted = String(request.headers['accept-encoding'] ?? '');
      const coding = /\bbr\b/.test(accepted) ? 'br' : /\bgzip\b/.test(accepted) ? 'gzip' : null;
      if (!coding) return reply.send(bytes);
      packed[coding] ??= coding === 'br' ? brotli(bytes) : gzip(bytes);
      return reply.header('Content-Encoding', coding).send(await packed[coding]);
    });
  }
  await registerApi(app, directory, async () => {
    const fs = await statfs(directory).catch(() => null);
    return {
      version,
      revision,
      free: fs ? fs.bavail * fs.bsize : null,
      total: fs ? fs.blocks * fs.bsize : null,
    };
  });
  await app.ready();
  // Preserve the existing HTTP server contract for the listener and tests.
  app.server.once('close', () => {
    void app.close();
  });
  return app.server;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const revision = await asset('revision.txt').then(
    (s) => s.trim(),
    (e) => {
      if (e.code === 'ENOENT') return 'local';
      throw e;
    },
  );
  const app = await createApp(process.env.DATA_DIR || './data', revision, process.env.LUMO_LABEL);
  app.listen(8080, process.env.HOST || '127.0.0.1');
  process.on('SIGTERM', () => app.close());
}
