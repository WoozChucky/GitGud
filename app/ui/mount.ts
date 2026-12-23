import type { ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';

// Overlays opened from code, not from a component, get a root of their own.
const roots = new WeakMap<HTMLElement, Root>();

export function mount(container: HTMLElement, node: ReactNode): void {
  let root = roots.get(container);
  if (!root) roots.set(container, root = createRoot(container));
  root.render(node);
}

export function unmount(container: HTMLElement): void {
  roots.get(container)?.unmount();
  roots.delete(container);
}
