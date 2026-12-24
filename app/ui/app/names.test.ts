import { expect, it } from 'vitest';
import names from './names.txt?raw';

// The native interface sorts the same names, in crates/gud-ui-core/tests/it/changes.rs.
it('sorts names in the order of names.txt', () => {
  const wanted = names.trimEnd().split(/\r?\n/);
  expect([...wanted].reverse().sort((a, b) => a.localeCompare(b))).toEqual(wanted);
});
