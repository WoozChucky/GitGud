import { useEffect, useRef, type KeyboardEvent, type ReactNode } from 'react';

const FOCUSABLE = 'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href]';

export type ModalProps = {
  overlayId?: string;
  overlayClass?: string;
  cardId?: string;
  cardClass?: string;
  label: string;
  /** Omit when dismissing by keyboard would silently throw work away. */
  onEscape?: () => void;
  /** Pressing the dimmed backdrop; omit to require an explicit choice. */
  onBackdrop?: () => void;
  children: ReactNode;
};

/** Backdrop + dialog card. Focus lands on `[data-autofocus]` (else the first
 * control), Tab cycles inside, and the previous focus returns on close. The
 * overlay itself is focusable, so keys keep working after a click on plain text. */
export function Modal(props: ModalProps) {
  const overlay = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const host = overlay.current!;
    const previous = document.activeElement;
    const target = host.querySelector<HTMLElement>('[data-autofocus]') ?? host.querySelector<HTMLElement>(FOCUSABLE) ?? host;
    target.focus();
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
    };
  }, []);

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key === 'Escape' && props.onEscape) {
      event.preventDefault();
      event.stopPropagation();
      props.onEscape();
      return;
    }
    if (event.key !== 'Tab') return;
    const controls = [...overlay.current!.querySelectorAll<HTMLElement>(FOCUSABLE)];
    if (!controls.length) return;
    const first = controls[0], last = controls[controls.length - 1];
    const active = document.activeElement;
    if (event.shiftKey && (active === first || active === overlay.current)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  }

  return <div id={props.overlayId} className={props.overlayClass} ref={overlay} tabIndex={-1} style={{ outline: 'none' }}
    onKeyDown={onKeyDown} onMouseDown={event => { if (event.target === event.currentTarget) props.onBackdrop?.(); }}>
    <div id={props.cardId} className={props.cardClass} role="dialog" aria-modal="true" aria-label={props.label}>
      {props.children}
    </div>
  </div>;
}
