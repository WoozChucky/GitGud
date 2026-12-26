import { act } from 'react';
import { vi } from 'vitest';
import { unmount } from './mount';
import type { Shell } from './shared/shell';

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });

/** Echoes the key plus its variables, so assertions do not depend on wording. */
export const t = (key: string, vars?: Record<string, unknown>) => vars ? key + ' ' + JSON.stringify(vars) : key;

export type Handler = (args: Record<string, any>) => unknown;

export function fakeShell(handlers: Record<string, Handler>) {
  const invoke = vi.fn((command: string, args: Record<string, unknown> = {}) => {
    const handler = handlers[command];
    if (!handler) return Promise.reject('unexpected command ' + command);
    try { return Promise.resolve(handler(args)); } catch (error) { return Promise.reject(error); }
  });
  return {
    profile: 'default', t, invoke: invoke as typeof invoke & Shell['invoke'], toast: vi.fn(), confirm: vi.fn(async () => true), openSettings: vi.fn(),
    formatTime: (iso: string) => 'at ' + iso,
  };
}

export function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

export function createHost() {
  const host = document.createElement('div');
  document.body.appendChild(host);
  return { host, dispose: () => { act(() => unmount(host)); host.remove(); } };
}

export const $ = <T extends HTMLElement = HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
export const texts = (selector: string) => [...document.querySelectorAll(selector)].map(node => node.textContent);
export const settle = () => act(async () => { await new Promise(resolve => setTimeout(resolve, 0)); });
export const click = (target: Element) => act(async () => { target.dispatchEvent(new MouseEvent('click', { bubbles: true })); });
export const press = (target: Element, key: string, init: KeyboardEventInit = {}) =>
  act(async () => { target.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, key, ...init })); });
export function type(target: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, value: string) {
  return act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(target), 'value')!.set!.call(target, value);
    target.dispatchEvent(new Event(target instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
  });
}
