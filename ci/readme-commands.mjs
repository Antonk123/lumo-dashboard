import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

// ci/smoke.sh and ci/upgrade.sh exercise these; the README must keep giving them as written.
const readme = readFileSync(new URL('../README.md', import.meta.url), 'utf8');
// A command is a whole line or an inline code span, so it cannot hide inside a longer one.
// The file name a backup is redirected to is the reader's choice.
const given = new Set(
  [...readme.split('\n'), ...Array.from(readme.matchAll(/`([^`\n]+)`/g), (match) => match[1])].map((text) =>
    text.trim().replace(/ > \S+$/, ''),
  ),
);
for (const command of [
  'docker compose up -d --wait',
  'docker compose exec lumo cat /app/data/setup-code',
  'docker compose pull && docker compose up -d --wait',
  'docker compose exec -T lumo /lumo backup create',
])
  assert.ok(given.has(command), `README.md no longer gives the command: ${command}`);
console.log('README install, upgrade and backup commands are present');
