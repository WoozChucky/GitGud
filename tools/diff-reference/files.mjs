import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

export const ROOT = fileURLToPath(new URL('../../', import.meta.url));
export const OUT = join(ROOT, 'crates/gud-diff/tests/reference');

/** The new text as edits of the old one, `[line, removed, added lines]`, which halves the size. */
export function pack({ name, old, new: now }) {
  const [a, b] = [old.split('\n'), now.split('\n')];
  const edits = [];
  let i = 0, j = 0;
  while (i < a.length || j < b.length) {
    if (a[i] === b[j] && i < a.length && j < b.length) { i++; j++; continue; }
    // The nearest line that both have next; its quality only matters for the size.
    let next = [a.length - i, b.length - j];
    search: for (let sum = 1; sum < next[0] + next[1]; sum++) {
      for (let x = Math.max(0, sum - (b.length - j)); x <= Math.min(sum, a.length - i); x++) {
        if (i + x < a.length && j + sum - x < b.length && a[i + x] === b[j + sum - x]) { next = [x, sum - x]; break search; }
      }
    }
    edits.push([i, next[0], b.slice(j, j + next[1])]);
    i += next[0]; j += next[1];
  }
  return { name, old, edits };
}

export function unpack({ name, old, edits }) {
  const lines = old.split('\n');
  for (const [at, removed, added] of edits.toReversed()) lines.splice(at, removed, ...added);
  return { name, old, new: lines.join('\n') };
}

export const readPairs = () => readFileSync(join(OUT, 'pairs.jsonl'), 'utf8').trimEnd().split('\n').map(line => unpack(JSON.parse(line)));
