import { useEffect, useRef, useState } from 'react';

export type GitPromptBridge = {
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  listen: <T>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void>;
  onError: (message: string) => void;
};
type Session = { session_id: string };

/** Requests from git helper processes, shown one at a time in arrival order.
 * `revision` changes when a session is replaced, so its editor starts over from
 * the new payload instead of showing (and then submitting) the superseded one. */
export function useSessionQueue<T extends Session>(bridge: GitPromptBridge, event: string, pendingCommand: string) {
  const [queue, setQueue] = useState<Array<{ item: T; revision: number }>>([]);
  const [busy, setBusy] = useState(false);
  const revision = useRef(0);
  const settling = useRef(false);

  useEffect(() => {
    let live = true;
    const listening = bridge.listen<T>(event, ({ payload }) => {
      if (!live || !payload?.session_id) return;
      const entry = { item: payload, revision: ++revision.current };
      setQueue(current => current.some(other => other.item.session_id === payload.session_id)
        ? current.map(other => other.item.session_id === payload.session_id ? entry : other)
        : [...current, entry]);
    });
    // Requests that arrived while the UI was loading.
    bridge.invoke<T[]>(pendingCommand).then(pending => {
      if (!live) return;
      setQueue(current => [
        ...pending.filter(item => !current.some(other => other.item.session_id === item.session_id))
          .map(item => ({ item, revision: ++revision.current })),
        ...current,
      ]);
    }, () => { /* backend not ready; later requests still arrive as events */ });
    return () => {
      live = false;
      void listening.then(stop => stop());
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
      // Usually the backend timed the request out: it is gone either way.
      bridge.onError(String(error));
    } finally {
      settling.current = false;
      setBusy(false);
      setQueue(current => current.filter(other => other.revision !== head.revision));
    }
  }

  return { current: queue[0] ?? null, busy, settle };
}
