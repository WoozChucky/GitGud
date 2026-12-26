// Writes what xterm.js, the terminal of the web interface, makes of the
// recorded sessions and of the streams in streams.mjs. README.md says how to run it.
//
// It works the colours out by itself, from the rules of xterm.js'
// DomRendererRowFactory, and shares nothing with the Rust code.

import { mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import headless from '@xterm/headless';
import { long, random, streams } from './streams.mjs';

/** How often a session is looked at on its way. */
const LOOKS = 12;

const ansi = [
  '2e3436', 'cc0000', '4e9a06', 'c4a000', '3465a4', '75507b', '06989a', 'd3d7cf',
  '555753', 'ef2929', '8ae234', 'fce94f', '729fcf', 'ad7fa8', '34e2e2', 'eeeeec',
];
const levels = [0x00, 0x5f, 0x87, 0xaf, 0xd7, 0xff];
const hex = (...parts) => parts.map(part => part.toString(16).padStart(2, '0')).join('');
for (const r of levels) for (const g of levels) for (const b of levels) ansi.push(hex(r, g, b));
for (let at = 0; at < 24; at++) ansi.push(hex(8 + at * 10, 8 + at * 10, 8 + at * 10));

/** Colour of text, of the background (`-` for the terminal's own), and letters for the rest. */
function style(cell) {
  const colour = (rgb, palette, value) => rgb ? hex(value >> 16 & 255, value >> 8 & 255, value & 255) : palette ? value : null;
  let text = colour(cell.isFgRGB(), cell.isFgPalette(), cell.getFgColor());
  let back = colour(cell.isBgRGB(), cell.isBgPalette(), cell.getBgColor());
  if (cell.isInverse()) [text, back] = [back ?? 'back', text ?? 'text'];
  if (typeof text === 'number' && text < 8 && cell.isBold()) text += 8;
  const name = value => typeof value === 'number' ? ansi[value] : value;
  // As it is drawn: 1 single, 2 double, 3 wavy, 4 dotted, 5 dashed.
  const underline = cell.isUnderline() ? `u${cell.extended.underlineStyle || 1}` : '';
  const has = [
    ['b', cell.isBold()], ['d', cell.isDim()], ['i', cell.isItalic()], [underline, underline],
    ['h', cell.isInvisible()], ['s', cell.isStrikethrough()],
  ];
  return `${name(text) ?? 'text'} ${name(back) ?? '-'} ${has.filter(([, on]) => on).map(([letter]) => letter).join('')}`.trim();
}

/** `[text, styles as "columns style", whether it goes on in the next row]` */
function row(buffer, y, end, columns) {
  const line = buffer.getLine(y);
  let text = '';
  const styles = [];
  for (let x = 0; x < columns; x++) {
    const cell = line.getCell(x);
    // The second half of a wide character; alone it is a blank.
    const rest = cell.getWidth() === 0 && line.getCell(x - 1)?.getWidth() === 2;
    if (!rest) text += cell.getChars() || ' ';
    const here = style(cell);
    const last = styles.at(-1);
    if (last?.[1] === here) last[0]++;
    else styles.push([1, here]);
  }
  const plain = styles.length === 1 && styles[0][1] === 'text -';
  // Behind the last row comes the first again.
  const wrapped = y + 1 < end && buffer.getLine(y + 1).isWrapped;
  return [text.trimEnd(), plain ? '' : styles.map(style => style.join(' ')).join(','), ...(wrapped ? [true] : [])];
}

function look(terminal, everything) {
  const buffer = terminal.buffer.active;
  const rows = [];
  const end = buffer.baseY + terminal.rows;
  for (let y = everything ? 0 : buffer.baseY; y < end; y++) rows.push(row(buffer, y, end, terminal.cols));
  while (rows.length && rows.at(-1).join() === ',') rows.pop();
  return { history: buffer.baseY, cursor: [buffer.cursorY, Math.min(buffer.cursorX, terminal.cols - 1)], rows };
}

const open = (cols, rows) => new headless.Terminal({ cols, rows, scrollback: 10000, allowProposedApi: true });
const write = (terminal, bytes) => new Promise(done => terminal.write(bytes, done));

async function session(bytes) {
  const terminal = open(80, 24);
  const looks = [];
  for (let at = 1, from = 0; at <= LOOKS; at++) {
    const to = Math.floor(bytes.length * at / LOOKS);
    await write(terminal, bytes.subarray(from, to));
    looks.push({ bytes: to, ...look(terminal, at === LOOKS) });
    from = to;
  }
  return looks;
}

const here = import.meta.dirname;
const json = value => JSON.stringify(value).replaceAll('],["', '],\n["').replaceAll('},{', '},\n{') + '\n';
mkdirSync(join(here, 'expected'), { recursive: true });
for (const file of readdirSync(join(here, 'sessions'))) {
  const looks = await session(readFileSync(join(here, 'sessions', file)));
  writeFileSync(join(here, 'expected', file.replace('.bin', '.json')), json(looks));
}
for (const [file, list] of [['streams.json', streams], ['random.json', random(1000)], ['long.json', long(60)]]) {
  const made = [];
  for (const [name, columns, screen, output] of list) {
    const terminal = open(columns, screen);
    await write(terminal, new TextEncoder().encode(output));
    made.push({ name, columns, screen, output, ...look(terminal, true) });
    terminal.dispose();
  }
  writeFileSync(join(here, file), json(made));
}
