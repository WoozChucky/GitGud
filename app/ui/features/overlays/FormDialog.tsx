import { useState, type FormEvent } from 'react';
import { Modal } from '../../shared/Modal';
import type { Translate } from '../../shared/shell';
import './dialog.css';

export type FormValues = Record<string, string | boolean>;
export type FormField = {
  name: string;
  label: string;
  type?: 'text' | 'password' | 'multiline' | 'checkbox' | 'select';
  value?: string | boolean;
  placeholder?: string;
  hint?: string;
  required?: boolean;
  options?: Array<{ value: string; label: string }>;
  /** Rewrites input as it is typed, e.g. spaces in branch names. */
  transform?: (value: string) => string;
  /** Adds a browse button that fills the field. */
  browse?: () => Promise<string | null>;
};
export type FormOptions = {
  title: string;
  message?: string;
  fields: FormField[];
  confirmLabel: string;
  /** Extra action beside the buttons, e.g. where to create a token. */
  link?: { label: string; open: (values: FormValues) => void };
  danger?: boolean;
  /** Resolves to an error message to keep the form open, or null when done. */
  submit: (values: FormValues) => Promise<string | null>;
};

export function FormDialog({ options, t, onClose }: { options: FormOptions; t: Translate; onClose: (done: boolean) => void }) {
  const [values, setValues] = useState<FormValues>(() =>
    Object.fromEntries(options.fields.map(field => [field.name, field.value ?? (field.type === 'checkbox' ? false : '')])));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const set = (field: FormField, value: string | boolean) =>
    setValues(current => ({ ...current, [field.name]: typeof value === 'string' && field.transform ? field.transform(value) : value }));
  const complete = options.fields.every(field => !field.required || String(values[field.name]).trim());

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy || !complete) return;
    setBusy(true);
    setError(null);
    const failure = await options.submit(values).catch(String);
    if (failure === null) onClose(true);
    else {
      setBusy(false);
      setError(failure);
    }
  }

  return <Modal overlayClass="gg-modal-overlay" cardClass="gg-modal-card" label={options.title} onEscape={() => onClose(false)}>
    <h3 className="gg-modal-title">{options.title}</h3>
    {options.message && <p className="gg-modal-msg">{options.message}</p>}
    <form className="gg-form" onSubmit={submit}>
      {options.fields.map((field, index) => {
        const value = values[field.name];
        if (field.type === 'checkbox') {
          return <label className="gg-check" key={field.name}>
            <input type="checkbox" name={field.name} checked={value === true} onChange={event => set(field, event.target.checked)}/>
            <span>{field.label}</span>
          </label>;
        }
        const common = { name: field.name, value: String(value), className: 'gg-modal-input', 'data-autofocus': index === 0 ? true : undefined };
        return <label className="gg-field" key={field.name}>
          <span>{field.label}</span>
          <span className="gg-field-row">
            {field.type === 'select' && <select {...common} onChange={event => set(field, event.target.value)}>
              {field.options?.map(option => <option key={option.value} value={option.value}>{option.label}</option>)}
            </select>}
            {field.type === 'multiline' && <textarea {...common} rows={6} spellCheck={false} placeholder={field.placeholder} onChange={event => set(field, event.target.value)}/>}
            {(!field.type || field.type === 'text' || field.type === 'password') && <input {...common} type={field.type ?? 'text'} spellCheck={false} autoComplete="off" placeholder={field.placeholder}
              onChange={event => set(field, event.target.value)}/>}
            {field.browse && <button type="button" onClick={() => {
              field.browse!().then(picked => { if (picked) set(field, picked); }, reason => setError(String(reason)));
            }}>{t('common.browse')}</button>}
          </span>
          {field.hint && <span className="hint">{field.hint}</span>}
        </label>;
      })}
      {error !== null && <p className="gg-form-error" role="alert">{error}</p>}
      <div className="gg-modal-actions">
        {options.link && <button type="button" className="btn-ghost gg-form-link" onClick={() => options.link!.open(values)}>{options.link.label}</button>}
        <button type="button" className="btn-ghost" onClick={() => onClose(false)}>{t('common.cancel')}</button>
        <button type="submit" className={options.danger ? 'btn-danger' : 'btn-primary'} disabled={busy || !complete}>{options.confirmLabel}</button>
      </div>
    </form>
  </Modal>;
}
