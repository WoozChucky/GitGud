export type Translate = (key: string, vars?: Record<string, unknown>) => string;

/** Something to do about a message. */
export type ToastAction = { label: string; title: string; act: () => void };

export type ConfirmOptions = { title: string; message?: string; confirmLabel?: string; danger?: boolean };

/** Capabilities the legacy shell lends to self-contained features. */
export type Shell = {
  /** The profile being shown. Commands that use its accounts are told. */
  profile: string;
  t: Translate;
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  toast: (message: string, isError?: boolean) => void;
  confirm: (options: ConfirmOptions) => Promise<boolean>;
  openSettings: (tab: string) => void;
  /** RFC3339 → the user's relative/absolute date preference. */
  formatTime: (iso: string) => string;
};

export function openUrl(shell: Shell, url: string): void {
  shell.invoke('open_in_browser', { url }).catch(error => shell.toast(String(error), true));
}
