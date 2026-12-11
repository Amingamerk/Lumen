// Fails the build if the UI preview (`pnpm preview:ui`) or its sample data got into it.
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const MARKS = ['lumen-ui-preview', 'previewBridge', 'Everything (5,000 songs)'];
const dir = process.argv[2] ?? 'dist/assets';
const found = [];
for (const name of readdirSync(dir)) {
  if (!/\.(js|css|html)$/.test(name)) continue;
  const text = readFileSync(join(dir, name), 'utf8');
  for (const mark of MARKS) if (text.includes(mark)) found.push(`${name}: ${mark}`);
}
if (found.length > 0) {
  console.error(`The build contains UI preview code:\n${found.join('\n')}`);
  process.exit(1);
}
console.log('build check: no UI preview code');
