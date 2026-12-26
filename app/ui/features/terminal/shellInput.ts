import type { Backend } from '../../app/backend';

type Size = { cols: number; rows: number };

/** What one shell is told. Calls made together can overtake each other on
 * their way to GitGud, so there is only ever one; what comes meanwhile waits,
 * and goes out together with the next. */
export class ShellInput {
  private waiting: Array<string | Size> = [];
  private sending = false;

  constructor(private backend: Backend, readonly id: string) {}

  write(data: string): void {
    const last = this.waiting.at(-1);
    if (typeof last === 'string') this.waiting[this.waiting.length - 1] = last + data;
    else this.waiting.push(data);
    void this.send();
  }

  /** Keeps its place between what is typed; of several in a row the last counts. */
  resize(size: Size): void {
    if (typeof this.waiting.at(-1) === 'object') this.waiting.pop();
    this.waiting.push(size);
    void this.send();
  }

  /** The shell has ended: forgets what still waits. */
  stop(): void {
    this.waiting = [];
  }

  private async send(): Promise<void> {
    if (this.sending) return;
    this.sending = true;
    const { id } = this;
    for (let next; (next = this.waiting.shift()) !== undefined;) {
      try {
        if (typeof next === 'string') await this.backend.invoke('terminal_write', { id, data: next });
        else await this.backend.invoke('terminal_resize', { id, cols: next.cols, rows: next.rows });
      } catch { /* the shell is gone, which its own event says */ }
    }
    this.sending = false;
  }
}
