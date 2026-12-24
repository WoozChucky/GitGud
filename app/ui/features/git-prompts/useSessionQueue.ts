import { useEffect, useRef, useState } from 'react';

export type GitPromptBridge = {
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  listen: <T>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void>;
  onError: (message: string) => void;
};
type Session = { session_id: string };

/** Requests from git helper processes, shown one at a time in arrival order.
 * `revision` changes when a session is replaced, so its editor starts over from
 * the new payload instead of showing (and then submitting) the superseded one.
 * `onGone` hears when the visible request can no longer be answered. */
export function useSessionQueue<T extends Session>(bridge: GitPromptBridge, event: string, pendingCommand: string, onGone: () => void) {
  const [queue, setQueue] = useState<Array<{ item: T; revision: number }>>([]);
  const [busy, setBusy] = useState(false);
  const revision = useRef(0);
  const settling = useRef(false);
  /** Sessions whose last request nobody waits for any more. */
  const gone = useRef(new Set<string>());
  const latest = useRef({ onGone, visible: '' });
  latest.current = { onGone, visible: queue[0]?.item.session_id ?? '' };

  useEffect(() => {
    let live = true;
    const listening = bridge.listen<T>(event, ({ payload }) => {
      if (!live || !payload?.session_id) return;
      gone.current.delete(payload.session_id);
      const entry = { item: payload, revision: ++revision.current };
      setQueue(current => current.some(other => other.item.session_id === payload.session_id)
        ? current.map(other => other.item.session_id === payload.session_id ? entry : other)
        : [...current, entry]);
    });
    const ending = bridge.listen<Session>('gud://prompt-gone', ({ payload }) => {
      if (!live || !payload?.session_id) return;
      gone.current.add(payload.session_id);
      setQueue(current => current.filter(other => other.item.session_id !== payload.session_id));
      if (latest.current.visible === payload.session_id) latest.current.onGone();
    });
    // Requests that arrived while the UI was loading.
    bridge.invoke<T[]>(pendingCommand).then(pending => {
      if (!live) return;
      setQueue(current => [
        ...pending.filter(item => !gone.current.has(item.session_id) && !current.some(other => other.item.session_id === item.session_id))
          .map(item => ({ item, revision: ++revision.current })),
        ...current,
      ]);
    }, () => { /* backend not ready; later requests still arrive as events */ });
    return () => {
      live = false;
      for (const listener of [listening, ending]) void listener.then(stop => stop());
    };
  }, []);

  /** Answers the visible request; a second click while it is in flight is
   * ignored rather than answering the next request in line. */
  async function settle(command: string, args: Record<string, unknown> = {}) {
    const head = queue[0];
    if (!head || settling.current) return;
    settling.current = true;
    setBusy(true);
    try {
      await bridge.invoke(command, { sessionId: head.item.session_id, ...args });
    } catch (error) {
      // The request is off the list either way.
      if (gone.current.has(head.item.session_id)) return; // which was said already
      if (String(error).startsWith('no pending ')) onGone();
      else bridge.onError(String(error));
    } finally {
      settling.current = false;
      setBusy(false);
      setQueue(current => current.filter(other => other.revision !== head.revision));
    }
  }

  return { current: queue[0] ?? null, busy, settle };
}
