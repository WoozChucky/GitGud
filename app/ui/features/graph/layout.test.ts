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
