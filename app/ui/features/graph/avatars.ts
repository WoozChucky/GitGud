import type { Backend } from '../../app/backend';

type Avatar = { url: string; image: HTMLImageElement };

/** Gravatar images by author, fetched once per session. Rows never wait for
 * them; subscribers repaint when one lands. */
export class Avatars {
  private entries = new Map<string, Avatar | null>();
  private listeners = new Set<() => void>();
  private version = 0;

  constructor(private invoke: Backend['invoke']) {}

  /** null while loading and for authors without an image. */
  get(email: string): Avatar | null {
    const key = email.trim().toLowerCase();
    if (!key) return null;
    if (!this.entries.has(key)) {
      this.entries.set(key, null);
      this.load(key).catch(() => { /* no image */ });
    }
    return this.entries.get(key)!;
  }

  private async load(email: string): Promise<void> {
    const source = await this.invoke<string>('gravatar_url', { email });
    if (!source) return;
    const response = await fetch(source, { mode: 'cors' });
    if (!response.ok) return; // d=404: not registered
    const url = URL.createObjectURL(await response.blob());
    const image = new Image();
    image.src = url;
    await image.decode();
    this.entries.set(email, { url, image });
    this.version++;
    for (const listener of [...this.listeners]) listener();
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };
  getVersion = () => this.version;
}
