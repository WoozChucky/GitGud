import { useState } from 'react';
import { Code } from '../diff/Code';
import type { Highlighted } from '../diff/highlight';

export type DiffHunk = { header: string; lines: string[] };
export type ChangesDiffProps = {
  view: { binary: boolean; hunks: DiffHunk[] };
  /** Colours of the whole file on either side, once known. */
  before?: Highlighted | null;
  after?: Highlighted | null;
  untracked: boolean;
  untrackedHint: string;
  binaryHint: string;
  emptyHint: string;
  actionLabel: string;
  onHunk: (index: number, hunk: DiffHunk) => Promise<unknown>;
};

function Hunk({ hunk, index, props }: { hunk: DiffHunk; index: number; props: ChangesDiffProps }) {
  const [busy, setBusy] = useState(false);
  const numbers = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(hunk.header);
  let oldLine = numbers ? Number(numbers[1]) : 0;
  let newLine = numbers ? Number(numbers[2]) : 0;
  async function act() {
    setBusy(true);
    try { await props.onHunk(index, hunk); }
    finally { setBusy(false); }
  }
  return <div className="hunk">
    <div className="hunk-head">
      <span className="hunk-head-text">{hunk.header}</span>
      {!props.untracked && <button className="stage-btn" disabled={busy} onClick={() => void act()}>{props.actionLabel}</button>}
    </div>
    {hunk.lines.map((line, i) => {
      const added = line.startsWith('+'), removed = line.startsWith('-'), context = line.startsWith(' ');
      const oldNumber = numbers && (removed || context) ? String(oldLine++) : '';
      const newNumber = numbers && (added || context) ? String(newLine++) : '';
      // Git keeps the carriage return of Windows line ends.
      const text = line.slice(1).replace(/\r$/, '');
      const pieces = removed ? props.before?.[Number(oldNumber) - 1] : props.after?.[Number(newNumber) - 1];
      return <div key={i} className={added ? 'dl dl-add' : removed ? 'dl dl-del' : 'dl'}>
        <span className="dl-num">{oldNumber}</span><span className="dl-num">{newNumber}</span><span className="dl-text">{added || removed || context ? <><span className="dl-sign">{line[0]}</span><Code text={text} pieces={pieces}/></> : line}</span>
      </div>;
    })}
  </div>;
}

function Hint({ text }: { text: string }) {
  return <p className="hint" style={{ padding: '6px 12px' }}>{text}</p>;
}

export function ChangesDiff(props: ChangesDiffProps) {
  return <>
    {props.untracked && <Hint text={props.untrackedHint} />}
    {props.view.binary ? <Hint text={props.binaryHint} />
      : props.view.hunks.length === 0 ? <Hint text={props.emptyHint} />
      : props.view.hunks.map((hunk, index) => <Hunk key={index} hunk={hunk} index={index} props={props} />)}
  </>;
}
