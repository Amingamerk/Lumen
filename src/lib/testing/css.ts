import { readFileSync } from 'node:fs';
import path from 'node:path';

/**
 * Reads `src/app.css` and expands local `@import './...'` directives in cascade
 * order so CSS contract tests work seamlessly across modularized stylesheets.
 */
export function readAppCss(entry = 'src/app.css'): string {
  const dir = path.dirname(entry);
  const raw = readFileSync(entry, 'utf8').replace(/\r\n/g, '\n');
  return raw.replace(
    /^@import\s+['"](\.[^'"]+)['"]\s*;/gm,
    (_, rel: string) => readAppCss(path.join(dir, rel)),
  );
}
