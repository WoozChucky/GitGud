import { useEffect, useMemo, useRef, useState } from 'react';
import type { Backend } from '../../app/backend';
import { uiState } from '../../app/ui-state';
import { Icon } from '../../shared/Icon';
import type { Translate } from '../../shared/shell';
import { useAsync } from '../../shared/useAsync';
import { Code } from './Code';
import { useHighlight } from './highlight';
import { ImageView, isImage } from './ImageView';
import { languageFor, loadMonaco } from './monaco';
import './diff.css';

type Mode = 'diff' | 'file' | 'blame';
export type CommitDiffProps = {
  invoke: Backend['invoke'];
  path: string;
  oid: string;
  file: string;
  t: Translate;
  formatTime: (seconds: number) => string;
  onClose: () => void;
  onJump: (oid: string) => void;
};

const SIDE_KEY = 'gg.diff.sideBySide';

/** One file of a commit: its changes, its full text, or who wrote each line. */
export function CommitDiff(props: CommitDiffProps) {
  const { invoke, path, oid, file, t } = props;
  const [mode, setMode] = useState<Mode>('diff');
  const [sideBySide, setSideBySide] = useState(() => uiState.get(SIDE_KEY) === 1);
  useEffect(() => setMode('diff'), [oid, file]);
  const tab = (value: Mode, label: string, title?: string) =>
    <button className={'seg-btn' + (mode === value ? ' active' : '')} aria-pressed={mode === value} title={title} onClick={() => setMode(value)}>{t(label)}</button>;
  return <section id="diff-surface" className="surface">
    <header className="surface-head">
      <button className="icon-btn" title={t('diffSurface.backTitle')} aria-label={t('diffSurface.backTitle')} onClick={props.onClose}><Icon name="back"/></button>
      <span className="surface-path" title={file}>{file}</span>
      <span className="spacer"/>
      {mode === 'diff' && !isImage(file) && <button className="seg-btn" title={t('diffSurface.sideBySideTitle')} aria-pressed={sideBySide} onClick={() => {
        uiState.set(SIDE_KEY, sideBySide ? 0 : 1);
        setSideBySide(!sideBySide);
      }}>{t(sideBySide ? 'diffSurface.sideBySide' : 'diffSurface.inline')}</button>}
      <div className="segment">
        {tab('diff', 'diffSurface.diffView')}{tab('file', 'diffSurface.fileView')}{tab('blame', 'tabs.commits.blame', t('tabs.commits.blameTitle'))}
      </div>
    </header>
    {mode === 'blame' ? <Blame key={oid + file} {...props}/>
      : isImage(file) ? <ImageView key={oid + file} {...{ invoke, path, file, t, mode }} target={`commit:${oid}`}/>
      : <FileView {...{ invoke, path, oid, file, t, mode, sideBySide }}/>}
  </section>;
}

function FileView({ invoke, path, oid, file, t, mode, sideBySide }: Pick<CommitDiffProps, 'invoke' | 'path' | 'oid' | 'file' | 't'> & { mode: 'diff' | 'file'; sideBySide: boolean }) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<{ updateOptions: (options: object) => void } | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    const cleanup: Array<{ dispose: () => void }> = [];
    setMessage(t('common.loading'));
    (async () => {
      const [sides, monaco] = await Promise.all([invoke<{ old: string; new: string }>('commit_file_sides', { path, oid, file }), loadMonaco()]);
      if (!live) return;
      setMessage(null);
      // An empty text still has one line, which would show as deleted.
      host.current!.classList.toggle('is-new', sides.old === '');
      const language = languageFor(monaco, file);
      const model = (text: string) => {
        const created = monaco.editor.createModel(text, language);
        cleanup.push(created);
        return created;
      };
      const options = {
        theme: 'gud-dark', readOnly: true, automaticLayout: true, minimap: { enabled: false }, fontSize: 12,
        fontFamily: 'Consolas, "Cascadia Mono", monospace', scrollBeyondLastLine: false, padding: { top: 6 },
      };
      if (mode === 'file') {
        cleanup.unshift(monaco.editor.create(host.current!, { ...options, model: model(sides.new) }));
        return;
      }
      const diff = monaco.editor.createDiffEditor(host.current!, {
        ...options, renderSideBySide: sideBySide, diffWordWrap: 'on', originalEditable: false, ignoreTrimWhitespace: false, renderOverviewRuler: false,
        // Start at the changes; the unchanged stretches unfold on demand.
        hideUnchangedRegions: { enabled: true, contextLineCount: 3, minimumLineCount: 3 },
      });
      cleanup.unshift(diff); // before the models it displays
      diff.setModel({ original: model(sides.old), modified: model(sides.new) });
      editor.current = diff;
    })().catch(error => { if (live) setMessage(String(error)); });
    return () => {
      live = false;
      editor.current = null;
      for (const item of cleanup) item.dispose();
    };
  }, [path, oid, file, mode]);
  useEffect(() => editor.current?.updateOptions({ renderSideBySide: sideBySide }), [sideBySide]);

  return <div className="surface-body">
    {message !== null && <p className="surface-message">{message}</p>}
    <div className="monaco-host" ref={host}/>
  </div>;
}

type BlameLine = { oid: string; line: number; author: string; author_mail: string; author_time: number; summary: string; content: string };
const BLAME_LIMIT = 5000;

function Blame({ invoke, path, oid, file, t, formatTime, onJump }: CommitDiffProps) {
  const { data, error } = useAsync(() => invoke<BlameLine[]>('repo_blame', { path, oid, file }), [path, oid, file]);
  const text = useMemo(() => data?.map(line => line.content).join('\n'), [data]);
  const colours = useHighlight(text, file);
  if (!data) return <p className="surface-message">{error ?? t('common.loading')}</p>;
  return <div id="commit-blame">
    {data.length > BLAME_LIMIT && <div className="blame-truncated">{t('tabs.commits.blameTruncated', { n: BLAME_LIMIT, total: data.length })}</div>}
    {data.slice(0, BLAME_LIMIT).map((line, index) => {
      // One label per run of lines from the same commit.
      const starts = index === 0 || data[index - 1].oid !== line.oid;
      return <div className={'blame-row' + (starts ? ' starts' : '')} key={line.line}>
        <button className="blame-gutter" title={`${line.summary}\n${line.author} <${line.author_mail}>`} tabIndex={starts ? 0 : -1} onClick={() => onJump(line.oid)}>
          {starts && <><span className="blame-oid">{line.oid.slice(0, 7)}</span><span className="blame-who">{line.author} · {formatTime(line.author_time)}</span></>}
        </button>
        <span className="blame-lineno">{line.line}</span>
        <span className="blame-text"><Code text={line.content} pieces={colours?.[index]}/></span>
      </div>;
    })}
  </div>;
}
