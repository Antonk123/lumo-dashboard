// Prints the CHANGELOG.md section for a version, without its heading: node ci/release-notes.mjs 0.5.0
import { readFileSync } from 'node:fs';

const version = process.argv[2];
const lines = readFileSync(new URL('../CHANGELOG.md', import.meta.url), 'utf8').split('\n');
const start = lines.findIndex((line) => line.startsWith('## ') && line.slice(3).split(' ')[0].replace(/^\[|\]$/g, '') === version);
const end = lines.findIndex((line, index) => index > start && line.startsWith('## '));
const section = start < 0 ? '' : lines.slice(start + 1, end < 0 ? undefined : end).join('\n').trim();

if (!section) {
  console.error(version ? `CHANGELOG.md has no section for ${version}` : 'Usage: node ci/release-notes.mjs VERSION');
  process.exit(1);
}
console.log(section);
