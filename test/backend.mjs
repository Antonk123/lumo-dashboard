// Run a real Rust listener against a disposable data directory.
import { spawn } from 'node:child_process';
import { constants } from 'node:fs';
import { access } from 'node:fs/promises';
import { request as httpRequest } from 'node:http';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

export const rust = process.env.LUMO_RUST_BIN || fileURLToPath(new URL('../native/target/debug/lumo', import.meta.url));

export async function startServer(directory, revision, label = 'My dashboard') {
  try {
    await access(rust, constants.X_OK);
  } catch (error) {
    throw new Error(`Build Lumo locally or set LUMO_RUST_BIN to an executable (tried ${rust})`, { cause: error });
  }
  const proc = spawn(rust, [], {
    stdio: ['ignore', 'ignore', 'pipe'],
    env: { ...process.env, HOST: '127.0.0.1', PORT: '0', DATA_DIR: directory,
      REVISION: revision, LUMO_LABEL: label },
  });
  let spawnError;
  proc.on('error', error => { spawnError = error; });
  const exited = new Promise(resolve => proc.once('close', resolve));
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
    throw spawnError ?? new Error(last || 'Rust server stopped during startup');
  } catch (error) {
    await close();
    throw error;
  } finally {
    clearTimeout(timer);
    proc.stderr.resume();
  }
}

export async function startApi(directory) {
  const server = await startServer(directory, 'test');
  return {
    close: server.close,
    request({ url, method = 'GET', payload, headers, localAddress = '127.0.0.1' }) {
      const body = typeof payload === 'string' ? payload : JSON.stringify(payload);
      if (body !== undefined) headers = { 'content-type': 'application/json', ...headers };
      return new Promise((resolve, reject) => {
        httpRequest(server.url + url, { method, headers, localAddress, agent: false }, res => {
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
