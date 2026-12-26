import type { Backend } from '../../app/backend';
import type { Translate } from '../../shared/shell';
import { ShellInput } from './shellInput';

type XTerm = {
  cols: number; rows: number; element?: HTMLElement;
  open: (host: HTMLElement) => void; write: (data: Uint8Array | string) => void; writeln: (line: string) => void;
  loadAddon: (addon: object) => void; focus: () => void; reset: () => void; dispose: () => void;
  onData: (handler: (data: string) => void) => void; onResize: (handler: (size: { cols: number; rows: number }) => void) => void;
  refresh: (first: number, last: number) => void;
};
type FitAddon = { fit: () => void };
type XTermGlobals = { Terminal: new (options: object) => XTerm; FitAddon: { FitAddon: new () => FitAddon } };
type Session = { term: XTerm; fit: FitAddon; host: HTMLElement; shell: ShellInput | null; starting: boolean; early: Map<string, Uint8Array[]> };

/** One shell per repository. It keeps running while hidden or while another
 * repository is shown; closing it or the repository ends it. */
export class TerminalSessions {
  private sessions = new Map<string, Session>();

  constructor(private backend: Backend, private t: () => Translate) {
    void backend.listen<{ id: string; data: string }>('gud://terminal-output', payload => {
      if (!payload) return;
      const bytes = Uint8Array.from(atob(payload.data), char => char.charCodeAt(0));
      for (const session of this.sessions.values()) {
        if (session.shell?.id === payload.id) return session.term.write(bytes);
      }
      // The shell can speak before `terminal_open` has returned its id.
      for (const session of this.sessions.values()) {
        if (session.starting) session.early.set(payload.id, [...session.early.get(payload.id) ?? [], bytes]);
      }
    });
    void backend.listen<{ id: string }>('gud://terminal-exit', payload => {
      for (const session of this.sessions.values()) {
        if (!payload || !session.shell || session.shell.id !== payload.id) continue;
        session.shell.stop();
        session.shell = null;
        session.term.writeln(`\r\n\x1b[90m[${this.t()('terminal.exited')}]\x1b[0m`);
      }
    });
  }

  /** Shows the repository's terminal in `parent`, starting a shell if needed. */
  attach(path: string, parent: HTMLElement): void {
    let session = this.sessions.get(path);
    if (!session) {
      session = this.create();
      this.sessions.set(path, session);
    }
    parent.replaceChildren(session.host);
    if (!session.term.element) session.term.open(session.host);
    this.fit(path);
    session.term.refresh(0, session.term.rows - 1);
    session.term.focus();
    if (!session.shell) void this.spawn(session, path);
  }

  fit(path: string): void {
    const session = this.sessions.get(path);
    if (session && session.host.clientWidth > 0 && session.host.clientHeight > 0) session.fit.fit();
  }

  /** Ends the shell and forgets its scrollback. */
  end(path: string): void {
    const session = this.sessions.get(path);
    if (!session) return;
    this.sessions.delete(path);
    session.host.remove();
    session.term.dispose();
    if (!session.shell) return;
    session.shell.stop();
    this.backend.invoke('terminal_close', { id: session.shell.id }).catch(() => { /* already gone */ });
  }

  endAllExcept(paths: string[]): void {
    for (const path of [...this.sessions.keys()]) if (!paths.includes(path)) this.end(path);
  }

  private create(): Session {
    const { Terminal, FitAddon } = window as unknown as XTermGlobals;
    const style = getComputedStyle(document.documentElement);
    const token = (name: string) => style.getPropertyValue(name).trim();
    const term = new Terminal({
      cursorBlink: true, fontSize: 13, fontFamily: 'Consolas, "Cascadia Mono", monospace',
      theme: { background: token('--bg'), foreground: token('--fg'), cursor: token('--accent'), selectionBackground: token('--accent-selection') },
    });
    const fit = new FitAddon.FitAddon();
    term.loadAddon(fit);
    const host = document.createElement('div');
    host.className = 'terminal-session';
    const session: Session = { term, fit, host, shell: null, starting: false, early: new Map() };
    term.onData(data => session.shell?.write(data));
    term.onResize(size => session.shell?.resize(size));
    return session;
  }

  private async spawn(session: Session, path: string): Promise<void> {
    if (session.starting) return;
    session.starting = true;
    try {
      const id = await this.backend.invoke<string>('terminal_open', { path, repo: path, cols: session.term.cols, rows: session.term.rows });
      if (this.sessions.get(path) !== session) { // closed while starting
        await this.backend.invoke('terminal_close', { id }).catch(() => {});
        return;
      }
      session.shell = new ShellInput(this.backend, id);
      for (const bytes of session.early.get(id) ?? []) session.term.write(bytes);
    } catch (error) {
      session.term.writeln(this.t()('terminal.startFailed', { error: String(error) }));
    } finally {
      session.starting = false;
      session.early.clear();
    }
  }
}
