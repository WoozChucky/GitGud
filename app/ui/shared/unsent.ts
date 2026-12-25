import { useSyncExternalStore } from 'react';
import type { Host } from './hosting';

/** `sending` while it is on its way: then it stays as it is. */
type Unsent = { text: string; sending: boolean };
const NOTHING: Unsent = { text: '', sending: false };
const unsent = new Map<string, Unsent>();
const listeners = new Set<() => void>();

function put(key: string, next: Unsent): void {
  if (next.text || next.sending) unsent.set(key, next); else unsent.delete(key);
  listeners.forEach(listener => listener());
}
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};
const START = (profile: string) => profile + '\0';

/** What a comment is about, for its text. The same repository can be open in
 * two profiles, which have nothing to do with each other. */
export const aboutPull = (host: Host, number: number) => START(host.profile) + ['pull', host.provider, host.server, host.repo.owner, host.repo.name, number].join('\0');
export const aboutIssue = (host: Host, number: number) => START(host.profile) + ['issue', host.provider, host.server, host.repo.owner, host.repo.name, number].join('\0');
export const aboutTicket = (profile: string, tracker: string, key: string) => START(profile) + [tracker, key].join('\0');

/** Its id is used again by another profile. */
export function forgetUnsent(profile: string): void {
  for (const key of [...unsent.keys()]) if (key.startsWith(START(profile))) unsent.delete(key);
}

/** Text that is typed to be sent. It outlives what it was typed in, goes once,
 * and is only gone when it has arrived. */
export function useUnsent(key: string) {
  const { text, sending } = useSyncExternalStore(subscribe, () => unsent.get(key) ?? NOTHING);
  return {
    text, sending,
    write: (next: string) => { if (!unsent.get(key)?.sending) put(key, { text: next, sending: false }); },
    /** `send` resolves to whether it arrived, and does not fail. */
    send: async (send: (body: string) => Promise<boolean>): Promise<void> => {
      const { text, sending } = unsent.get(key) ?? NOTHING;
      if (sending) return;
      put(key, { text, sending: true });
      const arrived = await send(text.trim());
      put(key, { text: arrived ? '' : text, sending: false });
    },
  };
}
