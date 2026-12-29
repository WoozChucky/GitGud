import type { Backend } from '../../app/backend';
import { Icon } from '../../shared/Icon';
import type { Translate } from '../../shared/shell';
import { useAsync } from '../../shared/useAsync';
import { ChangesDiff, type DiffHunk } from '../changes/ChangesDiff';
import type { ChangeEntry, ChangeSide } from '../changes/ChangesList';
import { useHighlight } from './highlight';
import { ImageView, isImage } from './ImageView';
import './diff.css';

type HunkView = { binary: boolean; hunks: DiffHunk[] };
export type WorkingDiffProps = {
  invoke: Backend['invoke'];
  path: string;
  entry: ChangeEntry;
  side: ChangeSide;
  /** Changes with every refresh, which reloads the diff. */
  revision: unknown;
  busy: boolean;
  t: Translate;
  onClose: () => void;
  onToggleFile: () => void;
  onHunk: (index: number, hunk: DiffHunk) => Promise<unknown>;
};

/** One working-tree file, staged or unstaged piece by piece. */
export function WorkingDiff(props: WorkingDiffProps) {
  const { entry, side, t } = props;
  return <section id="changes-surface" className="surface">
    <header className="surface-head">
      <button className="icon-btn" title={t('diffSurface.backTitle')} aria-label={t('diffSurface.backTitle')} onClick={props.onClose}><Icon name="back"/></button>
      <span className="surface-path" title={entry.path}>{entry.path}</span>
      <span className="badge">{t(side === 'staged' ? 'tabs.changes.stagedSection' : 'tabs.changes.unstagedSection')}</span>
      <span className="spacer"/>
      {entry.kind !== 'conflicted' && <button disabled={props.busy} onClick={props.onToggleFile}>{t(side === 'staged' ? 'tabs.changes.unstageFileAction' : 'tabs.changes.stageFileAction')}</button>}
    </header>
    <Body key={entry.path + side} {...props}/>
  </section>;
}

function Body(props: WorkingDiffProps) {
  const { invoke, path, entry, side, revision, t } = props;
  if (entry.kind !== 'conflicted' && !entry.path.endsWith('/') && isImage(entry.path)) {
    return <ImageView {...{ invoke, path, t, revision }} file={entry.path} mode="diff" target={entry.kind === 'untracked' ? 'untracked' : side}/>;
  }
  return <TextBody {...props}/>;
}

function TextBody({ invoke, path, entry, side, revision, t, onHunk }: WorkingDiffProps) {
  const folder = entry.kind === 'untracked' && entry.path.endsWith('/');
  const { data, error } = useAsync<HunkView | string>(() => {
    if (folder) return Promise.resolve(t('tabs.changes.untrackedNoDiff'));
    // Combined-format conflict diffs cannot be staged by hunk.
    if (entry.kind === 'conflicted') return invoke<string>('repo_diff', { path, target: 'staged', file: entry.path });
    return invoke<HunkView>('repo_diff_hunks', { path, target: entry.kind === 'untracked' ? 'untracked' : side, file: entry.path });
  }, [path, entry.path, side, revision]);
  const hunks = data !== null && typeof data !== 'string' && data.hunks.length > 0;
  // Whole files, because a hunk may start inside a comment or a string.
  const sides = useAsync(() => invoke<{ old: string; new: string }>('working_file_sides', { path, file: entry.path, staged: side === 'staged' }),
    [path, entry.path, side, data], hunks).data;
  const before = useHighlight(sides?.old, entry.path), after = useHighlight(sides?.new, entry.path);
  if (error !== null || data === null || typeof data === 'string') {
    return <pre className="surface-message">{error ?? (typeof data === 'string' ? data : t('common.loading'))}</pre>;
  }
  return <div id="changes-diff">
    <ChangesDiff view={data} before={before} after={after} untracked={entry.kind === 'untracked'}
      untrackedHint={t('tabs.changes.untrackedWholeFile')} binaryHint={t('tabs.changes.binaryNoHunks')} emptyHint={t('tabs.changes.noTextChanges')}
      actionLabel={t(side === 'staged' ? 'tabs.changes.unstageHunk' : 'tabs.changes.stageHunk')}
      onHunk={onHunk}/>
  </div>;
}
