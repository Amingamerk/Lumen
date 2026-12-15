// Fails the build if the UI preview (`pnpm preview:ui`) or its sample data got into it.
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const MARKS = ['lumen-ui-preview', 'previewBridge', 'Everything (5,000 songs)'];
const dir = process.argv[2] ?? 'dist';
const found = [];
const scan = (folder) => {
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const path = join(folder, entry.name);
    if (entry.isDirectory()) {
      scan(path);
      continue;
    }
    if (!/\.(js|css|html)$/.test(entry.name)) continue;
    const text = readFileSync(path, 'utf8');
    for (const mark of MARKS) if (text.includes(mark)) found.push(`${path}: ${mark}`);
  }
};
scan(dir);
if (found.length > 0) {
  console.error(`The build contains UI preview code:\n${found.join('\n')}`);
  process.exit(1);
}
console.log('build check: no UI preview code');
