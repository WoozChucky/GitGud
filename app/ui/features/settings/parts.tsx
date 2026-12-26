import { useEffect, useState, type ReactNode } from 'react';

export function Section({ id, title, hint, children }: { id?: string; title: string; hint?: string; children: ReactNode }) {
  return <section id={id} className="set-section"><h2>{title}</h2>{hint && <p className="hint">{hint}</p>}{children}</section>;
}

export function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return <label className="set-row"><span>{label}</span><span className="set-control">{children}{hint && <span className="hint">{hint}</span>}</span></label>;
}

export function Check({ label, checked, onChange }: { label: string; checked: boolean; onChange: (checked: boolean) => void }) {
  return <label className="set-check"><input type="checkbox" checked={checked} onChange={event => onChange(event.target.checked)}/><span>{label}</span></label>;
}

/** Saves when left or on Enter, so no half-typed path is ever stored. */
export function TextSetting({ label, value, placeholder, multiline, onSave }: {
  label: string; value: string; placeholder?: string; multiline?: boolean; onSave: (value: string) => void;
}) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const save = () => { if (text.trim() !== value) onSave(text.trim()); };
  const common = { 'aria-label': label, value: text, placeholder, spellCheck: false, onBlur: save };
  return multiline ? <textarea {...common} rows={3} onChange={event => setText(event.target.value)}/>
    : <input {...common} type="text" onChange={event => setText(event.target.value)} onKeyDown={event => { if (event.key === 'Enter') save(); }}/>;
}
