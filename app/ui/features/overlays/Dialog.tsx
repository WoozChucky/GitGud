import { useEffect, useRef, useState } from 'react';
import { Modal } from '../../shared/Modal';
import './dialog.css';

export type DialogProps = {
  title: string;
  message?: string;
  confirmLabel: string;
  cancelLabel: string;
  danger?: boolean;
  /** Present → prompt dialog with a text input; absent → confirm dialog. */
  input?: { value: string; placeholder?: string };
  /** `null` when cancelled; the input text (or '') when accepted. */
  onSettle: (value: string | null) => void;
};

export function Dialog(props: DialogProps) {
  const [value, setValue] = useState(props.input?.value ?? '');
  const input = useRef<HTMLInputElement>(null);
  const cancel = () => props.onSettle(null);
  useEffect(() => input.current?.select(), []);

  return <Modal overlayClass="gg-modal-overlay" cardClass="gg-modal-card" label={props.title} onEscape={cancel} onBackdrop={cancel}>
    <h3 className="gg-modal-title">{props.title}</h3>
    {props.message && <p className="gg-modal-msg">{props.message}</p>}
    {props.input && <input type="text" className="gg-modal-input" spellCheck={false} ref={input} data-autofocus
      placeholder={props.input.placeholder} value={value} onChange={event => setValue(event.target.value)}
      onKeyDown={event => {
        if (event.key !== 'Enter' || event.nativeEvent.isComposing) return;
        event.preventDefault();
        props.onSettle(value);
      }}/>}
    <div className="gg-modal-actions">
      <button type="button" className="btn-ghost" onClick={cancel}>{props.cancelLabel}</button>
      <button type="button" className={props.danger ? 'btn-danger' : 'btn-primary'} data-autofocus={props.input ? undefined : true}
        onClick={() => props.onSettle(value)}>{props.confirmLabel}</button>
    </div>
  </Modal>;
}
