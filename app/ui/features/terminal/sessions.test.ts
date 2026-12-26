import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Backend } from '../../app/backend';
import { TerminalSessions } from './sessions';

/** What the page sees of xterm.js. */
class Terminal {
  static last: Terminal;
  cols = 80; rows = 24; element?: HTMLElement;
  data: (text: string) => void = () => {};
  size: (size: { cols: number; rows: number }) => void = () => {};
  lines: string[] = [];
  constructor() { Terminal.last = this; }
  open(host: HTMLElement) { this.element = host; }
  onData(handler: Terminal['data']) { this.data = handler; }
  onResize(handler: Terminal['size']) { this.size = handler; }
  writeln(line: string) { this.lines.push(line); }
  write() {} loadAddon() {} focus() {} reset() {} dispose() {} refresh() {}
}

type Call = { command: string; args: Record<string, unknown>; settle: (error?: string) => void };
let under: Call[], arrived: string[], opened: number, handlers: Record<string, (payload: any) => void>;
let sessions: TerminalSessions;
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

/** Calls are on their way until the test lets them arrive. */
const backend = {
  invoke: vi.fn((command: string, args: Record<string, unknown> = {}) => {
    if (command === 'terminal_open') return Promise.resolve('term-' + ++opened);
    return new Promise((resolve, reject) => under.push({ command, args, settle: error => error ? reject(error) : resolve(null) }));
  }),
  listen: async (event: string, handler: (payload: any) => void) => { handlers[event] = handler; return () => {}; },
} as unknown as Backend;

/** The calls made last arrive first, until none is left. */
async function deliver(error?: string) {
  for (let call; (call = under.pop()); await tick()) {
    const { command, args } = call;
    arrived.push(command === 'terminal_write' ? `${args.id} ${args.data}` : `${args.id} ${command.slice(9)}` + (args.cols ? ` ${args.cols}x${args.rows}` : ''));
    call.settle(error);
  }
}
/** Without which shell, and with what was joined taken as one. */
const typed = () => arrived.map(text => text.replace(/^term-1 /, '')).join('');

beforeEach(async () => {
  vi.stubGlobal('Terminal', Terminal);
  vi.stubGlobal('FitAddon', { FitAddon: class { fit() {} } });
  [under, arrived, opened, handlers] = [[], [], 0, {}];
  sessions = new TerminalSessions(backend, () => key => key);
  sessions.attach('/a', document.createElement('div'));
  await tick();
});
afterEach(() => vi.unstubAllGlobals());

it('what is typed at once arrives in order', async () => {
  const text = 'echo in-order-0123456789-abcdefghijklmnopqrstuvwxyz > typed.txt\r';
  for (const key of text) Terminal.last.data(key);
  await deliver();
  expect(typed()).toBe(text);
});

it('one call at a time, with all that was typed meanwhile in the next', async () => {
  for (const key of 'dir') Terminal.last.data(key);
  expect(under.map(call => call.args)).toEqual([{ id: 'term-1', data: 'd' }]);
  await deliver();
  expect(arrived).toEqual(['term-1 d', 'term-1 ir']);
  Terminal.last.data('\r');
  await deliver();
  expect(arrived).toHaveLength(3);
});

it('a new size stays between what was typed before and after', async () => {
  const { data, size } = Terminal.last;
  data('a'); data('b');
  size({ cols: 90, rows: 30 }); size({ cols: 91, rows: 30 });
  data('c');
  size({ cols: 92, rows: 30 });
  await deliver();
  expect(arrived).toEqual(['term-1 a', 'term-1 b', 'term-1 resize 91x30', 'term-1 c', 'term-1 resize 92x30']);
});

it('goes on after a call that failed', async () => {
  Terminal.last.data('a'); Terminal.last.data('b');
  await deliver('the shell is busy');
  Terminal.last.data('c');
  await deliver();
  expect(typed()).toBe('abc');
});

it('repositories do not wait for each other', async () => {
  const first = Terminal.last;
  sessions.attach('/b', document.createElement('div'));
  await tick();
  first.data('a'); Terminal.last.data('b');
  expect(under.map(call => call.args.id)).toEqual(['term-1', 'term-2']);
});

it('a shell that ended is told nothing more, and the next one does not wait for it', async () => {
  Terminal.last.data('exit\r'); Terminal.last.data('lost');
  handlers['gud://terminal-exit']({ id: 'term-1' });
  Terminal.last.data('lost too');
  const exit = under.pop()!;
  sessions.attach('/a', document.createElement('div'));
  await tick();
  Terminal.last.data('dir');
  expect(under.map(call => call.args)).toEqual([{ id: 'term-2', data: 'dir' }]);
  exit.settle();
  await deliver();
  expect(arrived).toEqual(['term-2 dir']);
});

it('closing does not wait for what was typed', async () => {
  Terminal.last.data('a'); Terminal.last.data('b');
  sessions.end('/a');
  expect(under.map(call => call.command)).toEqual(['terminal_write', 'terminal_close']);
  await deliver();
  expect(arrived).toEqual(['term-1 close', 'term-1 a']);
});
