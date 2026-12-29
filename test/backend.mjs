// The same fixtures exercise the Node modules by default and a real Rust
// listener when LUMO_RUST_BIN is set. Only disposable directories belong here.
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { request } from 'node:http';
import { createInterface } from 'node:readline';
import Fastify from 'fastify';
import { registerApi } from '../api.mjs';
import { createApp } from '../server.mjs';

export const rust = process.env.LUMO_RUST_BIN;
export async function startServer(directory, revision, label = 'My dashboard', binary = rust) {
  if (!binary) {
    const server = await createApp(directory, revision, label);
    server.listen(0, '127.0.0.1');
    await once(server, 'listening');
    return {
      url: 'http://127.0.0.1:' + server.address().port,
      async close() {
        if (!server.listening) return;
        server.closeAllConnections();
        server.close();
        await once(server, 'close');
      },
    };
  }
  const proc = spawn(binary, [], {
    stdio: ['ignore', 'ignore', 'pipe'],
    env: { ...process.env, HOST: '127.0.0.1', PORT: '0', DATA_DIR: directory,
      REVISION: revision, LUMO_LABEL: label },
  });
  const exited = once(proc, 'close');
  const stop = () => proc.kill();
  process.once('exit', stop);
  const close = async () => {
    process.off('exit', stop);
    stop();
    await exited;
  };
  const timer = setTimeout(stop, 15000);
  try {
    let last = '';
    for await (const line of createInterface({ input: proc.stderr })) {
      const match = /^Listening on (127\.0\.0\.1:\d+)$/.exec(line);
      if (match) return { url: 'http://' + match[1], close };
      last = line;
    }
    throw new Error(last || 'Rust server stopped during startup');
  } catch (error) {
    await close();
    throw error;
  } finally {
    clearTimeout(timer);
  }
}

export async function startApi(directory) {
  if (!rust) {
    const app = Fastify();
    await registerApi(app, directory);
    return app;
  }
  const server = await startServer(directory, 'test');
  return {
    close: server.close,
    inject({ url, method = 'GET', payload, headers, remoteAddress }) {
      // The second Linux loopback address is a distinct TCP peer. No proxy
      // headers or test-mode overrides of the server's IP checks.
      const localAddress = !remoteAddress || remoteAddress === '127.0.0.1' ? '127.0.0.1' : '127.0.0.2';
      const body = typeof payload === 'string' ? payload : JSON.stringify(payload);
      if (body !== undefined) headers = { 'content-type': 'application/json', ...headers };
      return new Promise((resolve, reject) => {
        request(server.url + url, { method, headers, localAddress, agent: false }, res => {
          const chunks = [];
          res.on('error', reject);
          res.on('data', chunk => chunks.push(chunk));
          res.on('end', () => {
            const body = Buffer.concat(chunks).toString('utf8');
            const headers = { ...res.headers };
            if (headers['set-cookie']) headers['set-cookie'] = headers['set-cookie'][0];
            resolve({ statusCode: res.statusCode, headers, body, json: () => JSON.parse(body) });
          });
        }).on('error', reject).end(body);
      });
    },
  };
}
