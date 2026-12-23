import type { ReactNode } from 'react';
import { CardTimeValue, LabelChip } from './HoverCard';
import type { Issue, PullRequest } from './hosting';
import { Markdown } from './Markdown';
import type { Shell } from './shell';
import './detail-card.css';

/** What an issue or pull request is about, at a glance. A long description
 * fades out at the end; clicking the row shows all of it. */
export function DetailCard({ item, status, facts, shell }: {
  item: Issue | PullRequest; status: string; shell: Shell;
  /** Label key and value of what only this kind of item has. */
  facts: Array<[string, ReactNode]>;
}) {
  const { t } = shell;
  const fact = ([label, value]: [string, ReactNode]) => <div key={label}><dt>{t(label)}</dt><dd>{value}</dd></div>;
  return <div className="detail-card">
    <div className="detail-card-title"><span className="pulls-num">#{item.number}</span> {item.title}</div>
    <div className="detail-card-body" ref={body => { body?.classList.toggle('clipped', body.scrollHeight > body.clientHeight); }}>
      {item.body.trim() ? <Markdown text={item.body} onLink={() => {}} breaks/> : <p className="hint">{t('tabs.issues.noDescription')}</p>}
    </div>
    <dl className="detail-card-facts">
      {fact(['tooltip.status', status])}
      {item.labels.length > 0 && fact(['tooltip.labels', item.labels.map(label => <LabelChip label={label} key={label.name}/>)])}
      {facts.map(fact)}
      {fact(['tooltip.opened', <CardTimeValue iso={item.created_at} shell={shell}/>])}
      {fact(['tooltip.updated', <CardTimeValue iso={item.updated_at} shell={shell}/>])}
    </dl>
  </div>;
}
