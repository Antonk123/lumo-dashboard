import { createServer } from 'node:http';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const asset = name => readFile(new URL(name, import.meta.url), 'utf8');
const { version } = JSON.parse(await asset('package.json'));
const logo = await asset('fold.svg');
const escape = s => s.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');

async function settings(dir, label) {
  await mkdir(dir, { recursive: true });
  const file = join(dir, 'settings.json');
  try {
    await writeFile(file, JSON.stringify({ label }) + '\n', { flag: 'wx', mode: 0o600 });
  } catch (e) {
    if (e.code !== 'EEXIST') throw e;
  }
  const data = JSON.parse(await readFile(file, 'utf8'));
  if (typeof data?.label !== 'string' || !data.label.trim() || data.label.length > 80) {
    throw new Error('Invalid display label; existing data left untouched');
  }
  return data;
}

export async function createApp(directory, revision, initialLabel = 'My dashboard') {
  const { label } = await settings(directory, initialLabel);
  const html = `<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><title>Lumo · Delivery preview</title>
<style>body{margin:0;min-height:100svh;display:grid;place-items:center;background:#10141f;color:#f9fafe;font:16px system-ui,sans-serif}main{width:min(82%,540px);padding:3rem 0}svg{width:128px;height:auto}h1{font-size:clamp(2rem,6vw,3rem);letter-spacing:-.05em;overflow-wrap:anywhere;margin:1.6em 0 .4em}p{color:#b4c3dd;line-height:1.55}small{display:block;color:#a6caff;border-top:1px solid #ffffff20;margin-top:3rem;padding-top:1.2rem;font:14px monospace}</style>
<main>${logo}<h1>${escape(label)}</h1><p>Delivery preview · No services connected.</p><small>${escape(version)} · ${escape(revision.slice(0, 12))}</small></main></html>`;
  return createServer((req, res) => {
    res.setHeader('Cache-Control', 'no-store');
    res.setHeader('X-Content-Type-Options', 'nosniff');
    res.setHeader('Content-Security-Policy', "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'");
    if (!['GET', 'HEAD'].includes(req.method)) return res.writeHead(405, { Allow: 'GET, HEAD' }).end();
    if (req.url === '/') return res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' }).end(html);
    if (req.url === '/healthz') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      return res.end(JSON.stringify({ status: 'ok', version, revision }));
    }
    res.writeHead(404).end();
  });
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const revision = await asset('revision.txt').then(s => s.trim(), e => {
    if (e.code === 'ENOENT') return 'local';
    throw e;
  });
  const app = await createApp(process.env.DATA_DIR || './data', revision, process.env.LUMO_LABEL);
  app.listen(8080, process.env.HOST || '127.0.0.1');
  process.on('SIGTERM', () => app.close());
}
