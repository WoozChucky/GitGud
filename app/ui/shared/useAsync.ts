import { useEffect, useState } from 'react';

export type AsyncState<T> = { data: T | null; error: string | null; loading: boolean };

/** Runs `load` whenever `deps` change. A superseded or unmounted request never
 * writes state; earlier data stays visible until its replacement arrives. */
export function useAsync<T>(load: () => Promise<T>, deps: readonly unknown[], enabled = true): AsyncState<T> {
  const [state, setState] = useState<AsyncState<T>>({ data: null, error: null, loading: enabled });
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    setState(previous => ({ ...previous, loading: true }));
    load().then(
      data => { if (live) setState({ data, error: null, loading: false }); },
      error => { if (live) setState({ data: null, error: String(error), loading: false }); },
    );
    return () => { live = false; };
  }, [enabled, ...deps]);
  return state;
}
