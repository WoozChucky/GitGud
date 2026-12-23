import { Icon, type IconName } from './Icon';
import './empty-state.css';

export type EmptyStateProps = {
  icon: IconName;
  title: string;
  hint?: string;
  action?: { label: string; title?: string; id?: string; onClick: () => void };
  /** Tighter paddings and type for sidebar sections and small lists. */
  compact?: boolean;
};

export function EmptyState({ icon, title, hint, action, compact }: EmptyStateProps) {
  return <div className={'empty-state' + (compact ? ' compact' : '')}>
    <span className="empty-state-icon"><Icon name={icon}/></span>
    <span className="empty-state-title">{title}</span>
    {hint && <span className="empty-state-hint">{hint}</span>}
    {action && <button type="button" className="empty-state-action" id={action.id} title={action.title}
      onClick={action.onClick}>{action.label}</button>}
  </div>;
}
