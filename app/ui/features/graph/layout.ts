import type { GraphEdge, GraphFeed } from '../../app/types';

export const ROW_H = 28;
export const AVATAR_RING = 2;
const PAD = 8, AVATAR_R = 10, AVATAR_MIN = 6;
/** At full width an avatar clears its neighbours; at the least, lines and dots
 * can still be told apart. */
const LANE_MAX = 26, LANE_MIN = 9;
/** Edges are grouped by rows, so a frame only scans blocks near the viewport. */
const BLOCK_ROWS = 512;

/** Lanes in use, by commits or by lines passing them. */
export function countLanes(feed: GraphFeed): number {
  let last = 0;
  for (const row of feed.rows) last = Math.max(last, row.lane);
  for (const edge of feed.edges) last = Math.max(last, edge.lane);
  return last + 1;
}

/** How lanes are drawn. `avatar` is 0 when they are too narrow for pictures. */
export type Scale = { pitch: number; dot: number; avatar: number };

/** Squeezes the lanes into the column, so a busy history gets denser instead
 * of being cut off. Only below the least pitch does the graph need panning. */
export function fitLanes(lanes: number, band: number): Scale {
  const pitch = Math.max(LANE_MIN, Math.min(LANE_MAX, (band - 2 * PAD) / lanes));
  const avatar = Math.min(AVATAR_R, pitch / 2 - AVATAR_RING - 0.5);
  return { pitch, dot: Math.min(4, pitch / 2 - 1), avatar: avatar >= AVATAR_MIN ? avatar : 0 };
}
export const graphWidth = (lanes: number, pitch: number) => 2 * PAD + lanes * pitch;
export const laneX = (lane: number, pitch: number) => PAD + (lane + 0.5) * pitch;

/** `hue` is the lane whose colour the line has. */
export type Segment = { edge: GraphEdge; from: number; to: number; hue: number };

/** Edges as row indexes, bucketed by block. A parent that is not loaded counts
 * as the row after the last, so its line runs off the bottom. */
export function bucketEdges(feed: GraphFeed): Map<number, Segment[]> {
  const index = new Map(feed.rows.map((row, i) => [row.oid, i]));
  const buckets = new Map<number, Segment[]>();
  // A merge of an older commit runs past newer ones in a lane without commits.
  // In a colour of its own it would look like a branch, so it takes the one of
  // the line it leads to.
  const lineOf = (edge: GraphEdge) => edge.from_oid + ' ' + edge.lane;
  const inhabited = new Set(feed.edges.filter(edge => edge.lane === edge.to_lane || edge.lane === edge.from_lane).map(lineOf));
  for (const edge of feed.edges) {
    const from = index.get(edge.from_oid) ?? feed.rows.length, to = index.get(edge.to_oid);
    if (to === undefined) continue;
    const segment = { edge, from, to, hue: inhabited.has(lineOf(edge)) ? edge.lane : edge.from_lane };
    for (let block = Math.floor(Math.min(from, to) / BLOCK_ROWS); block <= Math.floor(Math.max(from, to) / BLOCK_ROWS); block++) {
      const list = buckets.get(block);
      if (list) list.push(segment);
      else buckets.set(block, [segment]);
    }
  }
  return buckets;
}

/** Segments touching the given rows, each once. */
export function segmentsBetween(buckets: Map<number, Segment[]>, first: number, last: number): Segment[] {
  const found = new Set<Segment>();
  for (let block = Math.floor(Math.max(0, first) / BLOCK_ROWS); block <= Math.floor(Math.max(0, last) / BLOCK_ROWS); block++) {
    for (const segment of buckets.get(block) ?? []) {
      if (Math.max(segment.from, segment.to) >= first && Math.min(segment.from, segment.to) <= last) found.add(segment);
    }
  }
  return [...found];
}

export type Columns = { ref: number; band: number };
export const REF_MIN = 60, BAND_MIN = 60, MESSAGE_MIN = 80;
const clamp = (value: number, min: number, max: number) => Math.round(Math.max(min, Math.min(Math.max(min, max), value)));

/** Column widths for the space available; `wanted` shows the graph at full
 * size, which it gets for up to a third of the pane. A saved preference is only clamped
 * for display, so it returns when the window grows again. */
export function fitColumns(available: number, wanted: number, preferred: Columns | null): Columns {
  let ref = preferred?.ref ?? 140, band = preferred?.band ?? clamp(wanted, 96, Math.max(260, available / 3));
  if (available <= 0) return { ref, band };
  if (!preferred && available < ref + band + 180) {
    ref = 84;
    band = Math.max(BAND_MIN, Math.min(band, available - ref - 180));
  }
  ref = clamp(ref, REF_MIN, available - BAND_MIN - MESSAGE_MIN);
  return { ref, band: clamp(band, BAND_MIN, available - ref - MESSAGE_MIN) };
}

const COLUMNS_KEY = 'gg.graph.columns';
export function loadColumns(): Columns | null {
  try {
    const saved = JSON.parse(localStorage.getItem(COLUMNS_KEY) ?? 'null');
    return saved && saved.ref >= REF_MIN && saved.band >= BAND_MIN ? { ref: saved.ref, band: saved.band } : null;
  } catch { return null; }
}
export function saveColumns(columns: Columns | null): void {
  if (columns) localStorage.setItem(COLUMNS_KEY, JSON.stringify(columns));
  else localStorage.removeItem(COLUMNS_KEY);
}
