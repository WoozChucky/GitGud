import { useEffect, useState } from 'react';
import { Modal } from '../../shared/Modal';
import './reflog.css';

export type ReflogEntry = { oid: string; selector: string; subject: string; date: string };
export type ReflogModalProps = {
  open: boolean;
  refs: string[];
  selectedRef: string;
  entries: ReflogEntry[] | null;
  diff: string | null;
  loadingDiff: boolean;
  labels: {
    title: string; selectTitle: string; close: string; hint: string; none: string;
    loading: string; noDiff: string;
  };
  onClose: () => void;
  onRefChange: (ref: string) => void;
  onSelectEntry: (entry: ReflogEntry) => void;
};

export function ReflogModal(props: ReflogModalProps) {
  const [selectedOid, setSelectedOid] = useState<string | null>(null);
  useEffect(() => setSelectedOid(null), [props.selectedRef, props.entries]);
  if (!props.open) return null;
  return <Modal overlayId="reflog-overlay" cardId="reflog-modal" label={props.labels.title} onEscape={props.onClose} onBackdrop={props.onClose}>
      <div id="reflog-head">
        <h3 data-i18n="repoHeader.reflog">{props.labels.title}</h3>
        <select id="reflog-ref" data-i18n-title="repoHeader.reflogSelectTitle" title={props.labels.selectTitle}
          value={props.selectedRef} onChange={event => props.onRefChange(event.target.value)}>
          <option value="">HEAD</option>
          {props.refs.map(ref => <option value={ref} key={ref}>{ref}</option>)}
        </select>
        <span className="spacer"></span>
        <button id="reflog-close" data-i18n="common.close" onClick={props.onClose}>{props.labels.close}</button>
      </div>
      <p className="hint" data-i18n="tabs.reflog.hint">{props.labels.hint}</p>
      <div id="reflog-list">
        {props.entries?.map(entry => <div className={'reflog-row' + (selectedOid === entry.oid ? ' selected' : '')}
          key={entry.oid + entry.selector} onClick={() => { setSelectedOid(entry.oid); props.onSelectEntry(entry); }}>
          <span className="reflog-selector">{entry.selector}</span>
          <span className="reflog-subject" title={entry.subject}>{entry.subject}</span>
          <span className="reflog-date hint">{entry.date}</span>
          <span className="reflog-oid hint" title={entry.oid}>{entry.oid.slice(0, 7)}</span>
        </div>)}
        {props.entries?.length === 0 && <p className="hint">{props.labels.none}</p>}
      </div>
      {props.loadingDiff && <pre id="reflog-diff">{props.labels.loading}</pre>}
      {!props.loadingDiff && props.diff !== null && <pre id="reflog-diff">{props.diff || props.labels.noDiff}</pre>}
  </Modal>;
}
