import type { ReactNode } from 'react';
import { mount, unmount } from '../../mount';
import type { ConfirmOptions, ToastAction, Translate } from '../../shared/shell';
import { CreatePull, type CreatePullOptions } from '../pull-requests/CreatePull';
import { About, type AboutInfo } from './About';
import { AiExplanation, type AnswerOptions, type AnswerState } from './AiExplanation';
import { ContextMenu, type MenuItem } from './ContextMenu';
import { Dialog, type DialogProps } from './Dialog';
import { FormDialog, type FormOptions } from './FormDialog';
import { ShortcutsOverlay } from './ShortcutsOverlay';
import { Toast } from './Toast';

/** Imperative entry points: each overlay gets its own body-level host, removed
 * with it, so overlays stack independently of whichever panel opened them. */
function openLayer() {
  const host = document.createElement('div');
  document.body.appendChild(host);
  let open = true;
  return {
    render(node: ReactNode) { if (open) mount(host, node); },
    /** Returns whether this call was the one that closed it. */
    close(): boolean {
      if (!open) return false;
      open = false;
      unmount(host);
      host.remove();
      return true;
    },
  };
}
type Layer = ReturnType<typeof openLayer>;

let toastLayer: Layer | null = null;
let toastId = 0;

export function showToast(message: string, isError: boolean, t: Translate, action?: ToastAction): void {
  toastLayer ??= openLayer();
  const layer = toastLayer;
  layer.render(<Toast key={++toastId} message={message} isError={isError} closeLabel={t('toasts.close')} action={action}
    onClose={() => layer.render(null)}/>);
}

export type MenuHandle = { close: () => void; update: (items: MenuItem[]) => void };
let currentMenu: MenuHandle | null = null;

/** One menu at a time: opening another closes the previous one first. */
export function openMenu(x: number, y: number, items: MenuItem[], options: { anchor?: HTMLElement; onClose?: () => void } = {}): MenuHandle {
  currentMenu?.close();
  const layer = openLayer();
  const close = () => {
    if (!layer.close()) return;
    if (currentMenu === handle) currentMenu = null;
    options.onClose?.();
  };
  const update = (next: MenuItem[]) => layer.render(<ContextMenu x={x} y={y} items={next} anchor={options.anchor} onClose={close}/>);
  const handle: MenuHandle = { close, update };
  currentMenu = handle;
  update(items);
  return handle;
}

export function closeMenu(): void {
  currentMenu?.close();
}

function openDialog(props: Omit<DialogProps, 'onSettle' | 'cancelLabel' | 'confirmLabel'> & { confirmLabel?: string }, t: Translate): Promise<string | null> {
  return new Promise(resolve => {
    const layer = openLayer();
    layer.render(<Dialog {...props} confirmLabel={props.confirmLabel ?? t('modal.confirm')} cancelLabel={t('common.cancel')}
      onSettle={value => { if (layer.close()) resolve(value); }}/>);
  });
}

export async function confirmDialog(options: ConfirmOptions, t: Translate): Promise<boolean> {
  return await openDialog(options, t) !== null;
}

export function promptDialog(options: { title: string; message?: string; value?: string; placeholder?: string }, t: Translate): Promise<string | null> {
  const { value = '', placeholder, ...rest } = options;
  return openDialog({ ...rest, input: { value, placeholder } }, t);
}

/** Resolves to whether the form was submitted successfully. */
export function openForm(options: FormOptions, t: Translate): Promise<boolean> {
  return new Promise(resolve => {
    const layer = openLayer();
    layer.render(<FormDialog options={options} t={t} onClose={done => { if (layer.close()) resolve(done); }}/>);
  });
}

export function openCreatePull(options: CreatePullOptions): void {
  const layer = openLayer();
  const close = () => { layer.close(); };
  layer.render(<CreatePull onClose={close} options={{
    ...options,
    onUnsupported: () => { close(); options.onUnsupported(); },
    onCreated: (...made) => { close(); options.onCreated(...made); },
  }}/>);
}

export function openShortcuts(t: Translate): void {
  const layer = openLayer();
  layer.render(<ShortcutsOverlay t={t} onClose={() => layer.close()}/>);
}

export function openAbout(info: AboutInfo | null, onLink: (url: string) => void, onReport: () => void, t: Translate): void {
  const layer = openLayer();
  layer.render(<About info={info} t={t} onLink={onLink} onReport={onReport} onClose={() => layer.close()}/>);
}

export type ExplanationHandle = { readonly open: boolean; answer: (text: string) => void; fail: (message: string) => void; close: () => void };
let currentExplanation: ExplanationHandle | null = null;

/** Each request owns its panel: a slow answer cannot overwrite a newer one, nor
 * reopen a panel the user already dismissed. */
export function openExplanation(options: AnswerOptions, t: Translate): ExplanationHandle {
  currentExplanation?.close();
  const layer = openLayer();
  let open = true;
  const show = (state: AnswerState) => layer.render(<AiExplanation options={options} state={state} t={t} onClose={handle.close}/>);
  const handle: ExplanationHandle = {
    get open() { return open; },
    answer: text => show({ kind: 'answer', text }),
    fail: text => show({ kind: 'error', text }),
    close: () => { open = false; layer.close(); },
  };
  currentExplanation = handle;
  show({ kind: 'waiting' });
  return handle;
}

/** True while a menu or dialog should keep global shortcuts from firing. */
export function overlayOpen(): boolean {
  return document.querySelector('.gg-menu, [role="dialog"]') !== null;
}
