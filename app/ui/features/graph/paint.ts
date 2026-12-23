import type { GraphFeed } from '../../app/types';
import type { Avatars } from './avatars';
import { AVATAR_RING, laneX, ROW_H, segmentsBetween, type Scale, type Segment } from './layout';

const LANES = ['#45c4b0', '#61afef', '#e5c07b', '#c678dd', '#e06c75', '#7eca93', '#d19a66'];

/** Lane colours come from the stylesheet, so canvas and chips cannot drift. */
export function readLaneColors(): string[] {
  const style = getComputedStyle(document.documentElement);
  const resolve = (name: string): string => {
    const value = style.getPropertyValue(name).trim();
    const alias = /^var\((--[\w-]+)\)$/.exec(value);
    return alias ? resolve(alias[1]) : value;
  };
  return LANES.map((fallback, index) => resolve(`--lane-${index + 1}`) || fallback);
}

export type Paint = {
  canvas: HTMLCanvasElement;
  width: number;
  height: number;
  /** Vertical scroll, and horizontal pan inside the graph column. */
  top: number;
  pan: number;
  scale: Scale;
  feed: GraphFeed;
  buckets: Map<number, Segment[]>;
  /** 1 when the uncommitted-changes row sits above the commits. */
  offset: number;
  colors: string[];
  avatars: Avatars | null;
};

/** Draws only what the viewport shows, whatever the size of the history. */
export function paintGraph({ canvas, width, height, top, pan, scale, feed, buckets, offset, colors, avatars }: Paint): void {
  const ctx = canvas.getContext('2d');
  if (!ctx) return;
  const ratio = window.devicePixelRatio || 1;
  const pixelWidth = Math.max(1, Math.round(width * ratio)), pixelHeight = Math.max(1, Math.round(height * ratio));
  if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) {
    canvas.width = pixelWidth;
    canvas.height = pixelHeight;
  }
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.clearRect(0, 0, width, height);
  const color = (lane: number) => colors[lane % colors.length];
  const x = (lane: number) => laneX(lane, scale.pitch) - pan;
  const y = (row: number) => (row + offset) * ROW_H + ROW_H / 2 - top;
  const circle = (cx: number, cy: number, radius: number) => {
    ctx.beginPath();
    ctx.arc(cx, cy, radius, 0, Math.PI * 2);
  };
  const first = Math.floor(top / ROW_H) - offset - 1, last = Math.ceil((top + height) / ROW_H) - offset + 1;

  // Each line has the colour of the lane it runs in. The main line is drawn
  // last, on top of the branches that cross into it.
  ctx.lineWidth = 1.5;
  ctx.lineJoin = 'round';
  const segments = segmentsBetween(buckets, first, last).sort((a, b) => b.edge.lane - a.edge.lane);
  for (const { edge, from, to } of segments) {
    const parentX = x(edge.from_lane), childX = x(edge.to_lane), laneAt = x(edge.lane);
    const childY = y(to), parentY = y(from);
    const curve = (x1: number, y1: number, x2: number, y2: number) => {
      const middle = (y1 + y2) / 2;
      ctx.bezierCurveTo(x1, middle, x2, middle, x2, y2);
    };
    ctx.strokeStyle = color(edge.lane);
    ctx.beginPath();
    ctx.moveTo(childX, childY);
    if (from - to === 1) curve(childX, childY, parentX, parentY);
    else {
      // Lane changes bend within one row, right next to the commit they
      // belong to. In between the line runs straight down its lane.
      if (childX !== laneAt) curve(childX, childY, laneAt, childY + ROW_H);
      const bend = parentX === laneAt ? parentY : parentY - ROW_H;
      ctx.lineTo(laneAt, bend);
      if (parentX !== laneAt) curve(laneAt, bend, parentX, parentY);
    }
    ctx.stroke();
  }

  const head = offset ? feed.rows.findIndex(row => row.is_head) : -1;
  if (offset) {
    const lane = head >= 0 ? feed.rows[head].lane : 0;
    ctx.strokeStyle = color(lane);
    ctx.setLineDash([3, 3]);
    if (head >= 0) {
      ctx.beginPath();
      ctx.moveTo(x(lane), y(-1) + 5);
      ctx.lineTo(x(lane), y(head));
      ctx.stroke();
    }
    circle(x(lane), y(-1), Math.min(5, scale.dot + 1));
    ctx.stroke();
    ctx.setLineDash([]);
  }

  for (let index = Math.max(0, first); index < Math.min(feed.rows.length, last + 1); index++) {
    const row = feed.rows[index];
    const cx = x(row.lane), cy = y(index);
    const image = scale.avatar ? avatars?.get(row.author_email)?.image : null;
    const radius = image ? scale.avatar + AVATAR_RING : row.is_head ? scale.dot + 1 : scale.dot;
    // A gap around the commit, so lines crossing the row do not run into it.
    ctx.globalCompositeOperation = 'destination-out';
    circle(cx, cy, radius + (row.is_head && !image ? 3.5 : 1.5));
    ctx.fill();
    ctx.globalCompositeOperation = 'source-over';
    if (image) {
      ctx.save();
      circle(cx, cy, scale.avatar);
      ctx.clip();
      ctx.drawImage(image, cx - scale.avatar, cy - scale.avatar, scale.avatar * 2, scale.avatar * 2);
      ctx.restore();
      circle(cx, cy, scale.avatar + AVATAR_RING / 2);
      ctx.strokeStyle = color(row.lane);
      ctx.lineWidth = AVATAR_RING;
      ctx.stroke();
      continue;
    }
    circle(cx, cy, radius);
    ctx.fillStyle = color(row.lane);
    ctx.fill();
    if (!row.is_head) continue;
    circle(cx, cy, radius + 2.5);
    ctx.strokeStyle = color(row.lane);
    ctx.lineWidth = 1.5;
    ctx.stroke();
  }
}
