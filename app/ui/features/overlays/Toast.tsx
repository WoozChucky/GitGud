import { useEffect } from 'react';
import { Icon } from '../../shared/Icon';
import type { ToastAction } from '../../shared/shell';
import './toast.css';

export type ToastProps = { message: string; isError: boolean; closeLabel: string; action?: ToastAction; onClose: () => void };

/** The controller keys each toast, so a new message restarts both the slide-in
 * animation and the countdown. Errors stay longer, and so does
 * what has a button. */
export function Toast({ message, isError, closeLabel, action, onClose }: ToastProps) {
  useEffect(() => {
    const timer = setTimeout(onClose, action ? 12000 : isError ? 8000 : 3500);
    return () => clearTimeout(timer);
  }, []);
  return <div id="toast" className={'in' + (isError ? ' error' : '')} role={isError ? 'alert' : 'status'}>
    <span className="toast-icon"><Icon name={isError ? 'cross' : 'check'}/></span>
    <span className="toast-msg">{message}</span>
    {action && <button type="button" className="toast-action" title={action.title} onClick={() => { onClose(); action.act(); }}>{action.label}</button>}
    <button type="button" className="toast-close" title={closeLabel} aria-label={closeLabel} onClick={onClose}><Icon name="cross"/></button>
  </div>;
}
