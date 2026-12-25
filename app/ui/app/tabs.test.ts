import { describe, expect, it } from 'vitest';
import cases from './tab-cases.json';
import { gapAt, landing, pull, stepGap, type RepoTab } from './workspace';

// tab-cases.json is for both interfaces: crates/gud-ui-core/tests/it/tabs.rs
// reads it too. Tabs with a slash are submodules of what is before it.
const opened = (names: string): RepoTab[] => names.split(' ').map(path => ({ path, alias: null, parent: path.match(/^(.*)\/[^/]+$/)?.[1] ?? null }));
const names = (tabs?: RepoTab[]) => tabs?.map(tab => tab.path).join(' ') ?? null;

describe('a tab that is moved', () => {
  it.each(cases.drops)('$drag in $open keeps submodules with their repository', ({ open, drag, lines, orders }) => {
    const tabs = opened(open);
    expect([lines.length, orders.length]).toEqual([tabs.length + 1, tabs.length + 1]);
    const lands = lines.map((_, gap) => landing(tabs, drag, gap));
    expect(lands.map(land => land?.line ?? null)).toEqual(lines);
    expect(lands.map(land => names(land?.tabs))).toEqual(orders);
    // Tabs were closed since the place was looked up.
    expect(landing(tabs, drag, tabs.length + 1)).toBeNull();
  });

  it.each(cases.steps)('$move in $open passes one neighbour with its submodules', ({ open, move, left, right }) => {
    const tabs = opened(open);
    const after = (back: boolean) => {
      const gap = stepGap(tabs, move, back);
      return gap === null ? null : names(landing(tabs, move, gap)?.tabs);
    };
    expect([after(true), after(false)]).toEqual([left, right]);
  });
});

describe('the mouse over the tabs', () => {
  it.each(cases.gaps)('is on one side of the middle of a tab: $why', ({ seen, tabs, at }) => {
    expect(at.map(([x]) => [x, gapAt(x, seen, tabs)])).toEqual(at);
  });
  it.each(cases.pulls)('pulls at the edges: $why', ({ seen, at }) => {
    expect(at.map(([x]) => [x, pull(x, seen) + 0])).toEqual(at);
  });
});
