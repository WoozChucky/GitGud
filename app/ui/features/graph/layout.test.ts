import { beforeEach, describe, expect, it } from 'vitest';
import { BAND_MIN, bucketEdges, countLanes, fitColumns, fitLanes, graphWidth, laneX, loadColumns, MESSAGE_MIN, REF_MIN, saveColumns, segmentsBetween } from './layout';

describe('graph columns', () => {
  it('leaves room for the message in any window', () => {
    for (const available of [300, 500, 900, 2000]) {
      for (const preferred of [null, { ref: 900, band: 900 }]) {
        const { ref, band } = fitColumns(available, 1200, preferred);
        expect(ref).toBeGreaterThanOrEqual(REF_MIN);
        expect(band).toBeGreaterThanOrEqual(BAND_MIN);
        expect(ref + band).toBeLessThanOrEqual(available - MESSAGE_MIN);
      }
    }
  });
  beforeEach(() => localStorage.clear());
  it('remembers widths and ignores nonsense', () => {
    saveColumns({ ref: 200, band: 150 });
    expect(loadColumns()).toEqual({ ref: 200, band: 150 });
    localStorage.setItem('gg.graph.columns', '{"ref":-5}');
    expect(loadColumns()).toBeNull();
    localStorage.setItem('gg.graph.columns', 'x');
    expect(loadColumns()).toBeNull();
  });
});

it('finds every edge that crosses the visible rows, once', () => {
  const rows = Array.from({ length: 2000 }, (_, n) => ({ oid: 'c' + n, lane: 0 }));
  const edge = (from: number, to: number) => ({ from_oid: 'c' + from, to_oid: 'c' + to });
  const buckets = bucketEdges({ rows, edges: [edge(0, 1999), edge(10, 11), edge(700, 701), edge(5, 5000)] } as never);
  const found = (first: number, last: number) => segmentsBetween(buckets, first, last).map(({ from, to }) => [from, to]);
  expect(found(690, 720)).toEqual([[0, 1999], [700, 701]]);
  expect(found(500, 530)).toEqual([[0, 1999]]);
  expect(found(0, 1999)).toHaveLength(3);
});

it('leads a line to an unloaded parent off the bottom', () => {
  const feed = { rows: [{ oid: 'a', lane: 0 }, { oid: 'b', lane: 0 }], edges: [{ from_oid: 'unloaded', to_oid: 'a', lane: 3 }] } as never;
  expect(segmentsBetween(bucketEdges(feed), 0, 1).map(({ from, to }) => [from, to])).toEqual([[2, 0]]);
  expect(countLanes(feed)).toBe(4); // lines count, not only commits
});

it('gives a line without commits the colour of the line it leads to', () => {
  const rows = ['merge', 'tip', 'old', 'root'].map(oid => ({ oid, lane: oid === 'merge' ? 0 : 1 }));
  const edge = (to_oid: string, from_oid: string, to_lane: number, lane: number, from_lane = 1) => ({ to_oid, from_oid, to_lane, lane, from_lane });
  const hues = (...edges: object[]) => segmentsBetween(bucketEdges({ rows, edges } as never), 0, 9).map(({ hue }) => hue);
  // `merge` takes in `old`, going round `tip`, which came later.
  expect(hues(edge('merge', 'old', 0, 2), edge('tip', 'old', 1, 1))).toEqual([1, 1]);
  // With a commit of its own in the lane, or running off the bottom, it keeps its colour.
  expect(hues(edge('merge', 'old', 0, 2), edge('side', 'old', 2, 2), edge('tip', 'gone', 1, 3, 3))).toEqual([2, 3]);
});

describe('lanes', () => {
  it('get narrower instead of being cut off', () => {
    for (const lanes of [1, 4, 9, 15, 26]) {
      const { pitch } = fitLanes(lanes, 260);
      expect(graphWidth(lanes, pitch)).toBeLessThanOrEqual(260);
      expect(laneX(lanes - 1, pitch)).toBeLessThan(260);
    }
    expect(fitLanes(9, 260)).toMatchObject({ pitch: 26, avatar: 10 });
  });
  it('lose the pictures before they overlap, and stay readable at the limit', () => {
    for (let lanes = 1; lanes < 80; lanes++) {
      const { pitch, dot, avatar } = fitLanes(lanes, 260);
      expect(2 * avatar).toBeLessThan(pitch);
      expect(2 * dot).toBeLessThan(pitch);
      expect(dot).toBeGreaterThanOrEqual(3);
    }
  });
});
