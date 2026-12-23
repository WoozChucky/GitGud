import './toggle.css';

export function Toggle<T extends string>({ id, className, options, value, onChange }: {
  id: string; className: string; options: Array<{ value: T; label: string }>; value: T; onChange: (value: T) => void;
}) {
  return <div id={id}>{options.map(option => <button key={option.value} aria-pressed={option.value === value}
    className={`toggle-button ${className}` + (option.value === value ? ' active' : '')} onClick={() => onChange(option.value)}>{option.label}</button>)}</div>;
}
