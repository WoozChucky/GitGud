import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';

/** Holds git's questions above every other dialog. The keyboard stays with the
 * topmost one, so that a password is never typed into something it covers.
 * `top` names that question, or is null when git asks nothing. */
export function PromptLayer({ top, children }: { top: string | null; children: ReactNode }) {
  const [host] = useState(() => Object.assign(document.createElement('div'), { id: 'git-prompts' }));
  const before = useRef<Element | null>(null);
  const open = top !== null;

  // Attached only while needed, so that it comes after the dialogs open by then.
  useLayoutEffect(() => {
    if (!open) return;
    before.current = document.activeElement;
    document.body.appendChild(host);
    return () => host.remove();
  }, [open]);

  // A dialog that opens or closes underneath moves the focus: take it back.
  useEffect(() => {
    if (!open) return;
    const onFocus = (event: FocusEvent) => hold(host, event.relatedTarget);
    document.addEventListener('focusin', onFocus);
    return () => {
      document.removeEventListener('focusin', onFocus);
      giveBack(before.current);
    };
  }, [open]);

  // A question that was answered, or that arrived below the topmost one.
  useEffect(() => { if (open) hold(host, null); }, [top]);

  return createPortal(children, host);
}

function hold(host: HTMLElement, last: EventTarget | null) {
  const overlay = host.lastElementChild;
  if (!(overlay instanceof HTMLElement) || overlay.contains(document.activeElement)) return;
  const target = last instanceof HTMLElement && overlay.contains(last) ? last : overlay.querySelector<HTMLElement>('[data-autofocus]');
  (target ?? overlay).focus();
}

/** Back to where the focus was, unless a dialog now covers that place or it can
 * no longer take the focus, like the button of a form that waits for git. */
function giveBack(before: Element | null) {
  const dialog = [...document.querySelectorAll('[role="dialog"][aria-modal="true"]')].at(-1)?.parentElement;
  if (before instanceof HTMLElement && before.isConnected && (!dialog || dialog.contains(before))) before.focus();
  if (dialog && !dialog.contains(document.activeElement)) dialog.focus();
}
