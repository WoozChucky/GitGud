export type Backend = {
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  listen: <T>(event: string, handler: (payload: T) => void) => Promise<() => void>;
};

type TauriGlobal = {
  core: { invoke: Backend['invoke'] };
  event: { listen: <T>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void> };
};

export function tauriBackend(): Backend {
  const { core, event } = (window as unknown as { __TAURI__: TauriGlobal }).__TAURI__;
  return {
    invoke: core.invoke,
    listen: (name, handler) => event.listen(name, ({ payload }) => handler(payload as never)),
  };
}
