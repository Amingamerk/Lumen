// Runs SQL on the throwaway library of a --list run. Used by milestone-check.ps1.
// Usage: node milestone-check-db.mjs <library.db> <file.sql> <exec|query>
// "exec" runs the whole file in one transaction. "query" runs its one statement and prints the rows as base64 of
// UTF-8 JSON, so titles survive the console encoding.
import { Buffer } from 'node:buffer';
import { readFileSync } from 'node:fs';
import process from 'node:process';
import { DatabaseSync } from 'node:sqlite';

const [path, file, mode] = process.argv.slice(2);
const sql = readFileSync(file, 'utf8');
const db = new DatabaseSync(path, { readOnly: mode === 'query' });
db.exec('PRAGMA busy_timeout = 5000');
if (mode === 'query') {
  console.log(Buffer.from(JSON.stringify(db.prepare(sql).all())).toString('base64'));
} else if (mode === 'exec') {
  db.exec(`BEGIN;\n${sql}\nCOMMIT;`);
} else {
  throw new Error(`unknown mode ${mode}`);
}
db.close();
