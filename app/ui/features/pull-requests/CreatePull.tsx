import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react';
import { joinMessage, splitMessage } from '../../app/drafts';
import { uiState } from '../../app/ui-state';
import type { Host, PullRequest } from '../../shared/hosting';
import { Icon } from '../../shared/Icon';
import { Modal } from '../../shared/Modal';
import { PROVIDERS, type Provider } from '../../shared/providers';
import type { Shell } from '../../shared/shell';
import { useAsync } from '../../shared/useAsync';
import './create-pull.css';

export type PullTarget = {
  repo: { owner: string; name: string }; default_branch: string | null; branches: string[];
  /** The local remote for this repository. */
  remote: string | null;
};
/** The branch's own repository first, then the one that is a fork of. */
export type PullTargets = { host: Host; provider: Provider; targets: PullTarget[] };
type PullCommits = { total: number; commits: Array<{ subject: string; body: string }> };
type Text = { title: string; body: string };

export type CreatePullOptions = {
  shell: Shell;
  path: string;
  /** Where the branch has been pushed to. */
  remote: string;
  branch: string;
  /** Name of the AI provider in use; null when none is set up. */
  ai: string | null;
  /** The host is not known or not connected. */
  onUnsupported: () => void;
  /** `host` is that of the repository it went into. */
  onCreated: (pr: PullRequest, target: PullTarget, host: Host) => void;
};

/** What was typed and not used yet, by repository and branch. */
const DRAFT_KEY = 'gg.pull-draft.';
function unfinished(key: string): Text | null {
  const saved = uiState.get(key) as Partial<Text> | null;
  return saved && typeof saved.title === 'string' && typeof saved.body === 'string' ? { title: saved.title, body: saved.body } : null;
}
const EMPTY: Text = { title: '', body: '' };
const filled = (text: Text) => !!(text.title.trim() || text.body.trim());
const nameOf = ({ repo }: PullTarget) => `${repo.owner}/${repo.name}`;

export function CreatePull({ options, onClose }: { options: CreatePullOptions; onClose: () => void }) {
  const { shell, path, remote, ai } = options;
  const { t } = shell;
  const key = `${DRAFT_KEY}${path}.${options.branch}`;
  const [attempt, setAttempt] = useState(0);
  const { data, error: loadError, loading } = useAsync(() => shell.invoke<PullTargets | null>('pull_targets', { profile: shell.profile, path, remote }), [attempt]);
  // What is new is told from the last fetch, so there has to be a recent one.
  const [fetched, setFetched] = useState<'waiting' | 'done' | 'failed'>('waiting');
  useEffect(() => {
    shell.invoke<{ ran: boolean }>('fetch_in_background', { path }).then(({ ran }) => setFetched(ran ? 'done' : 'failed'), () => setFetched('failed'));
  }, []);
  const [head, setHead] = useState(options.branch);
  const [picked, setPicked] = useState<{ target?: number; base?: string }>({});
  // null until the user or the AI wrote something: the commits fill it in.
  const [own, setOwn] = useState<Text | null>(() => unfinished(key));
  const [replaced, setReplaced] = useState<Text | null>(null);
  const [draft, setDraft] = useState(false);
  const [writing, setWriting] = useState<symbol | null>(null);
  const current = useRef<symbol | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const unsupported = !loading && loadError === null && data === null;
  useEffect(() => { if (unsupported) queueMicrotask(options.onUnsupported); }, [unsupported]);

  const source = data?.targets[0];
  // Forks are mostly made to contribute to their parent.
  const index = picked.target ?? (data ? data.targets.length - 1 : 0);
  const target = data?.targets[index];
  const bases = target?.branches.filter(name => target !== source || name !== head) ?? [];
  const wanted = picked.base ?? target?.default_branch;
  // What is not offered any more has to be chosen again.
  const base = wanted && bases.includes(wanted) ? wanted : '';
  const range = { base: `refs/remotes/${target?.remote ?? remote}/${base}`, head: `refs/remotes/${remote}/${head}` };
  const rangeKey = range.base + '\0' + range.head;
  const answer = useAsync(async () => ({ rangeKey, ...await shell.invoke<PullCommits>('pull_commits', { path, ...range }) }), [rangeKey, fetched], !!base).data;
  const known = base && answer?.rangeKey === rangeKey ? answer : null;
  // Without a remote for the target, its branches here may be other ones.
  const nothing = known?.total === 0 && (target === source || !!target?.remote);
  const only = known?.total === 1 && known.commits.length ? { title: known.commits[0].subject, body: known.commits[0].body } : EMPTY;
  const text = own ?? only;

  function write(next: Text | null) {
    setOwn(next);
    uiState.set(key, next && filled(next) ? next : null);
  }
  function stopWriting() {
    current.current = null;
    setWriting(null);
  }
  async function writeWithAi() {
    const request = Symbol();
    current.current = request;
    setWriting(request);
    setError(null);
    try {
      const reply = await shell.invoke<string>('ai_generate_pull_request', {
        profile: shell.profile, path, ...range, branch: head, into: base, draft: own ? joinMessage({ summary: text.title, description: text.body }) : '',
      });
      if (current.current !== request) return; // stopped or closed meanwhile
      const { summary, description } = splitMessage(reply);
      setReplaced(filled(text) ? text : null);
      write({ title: summary, body: description });
    } catch (reason) {
      if (current.current === request) setError(String(reason));
    }
    if (current.current === request) stopWriting();
  }
  useEffect(() => () => { current.current = null; }, []);

  const noRange = !base ? t('createPull.needsBase') : nothing ? t('createPull.noCommits', { base }) : null;
  // After a failed fetch the host decides: it may know of commits not seen here.
  const missing = !base || (nothing && fetched !== 'failed') ? noRange : !text.title.trim() ? t('createPull.needsTitle') : null;
  const ready = !!target && missing === null && !busy && writing === null;
  async function submit(event?: FormEvent) {
    event?.preventDefault();
    if (!ready) return;
    setBusy(true);
    setError(null);
    try {
      const pr = await shell.invoke<PullRequest>('create_pull', {
        host: data!.host, repo: target.repo, head, base, title: text.title.trim(), body: text.body.trim(), draft,
      });
      uiState.set(key, null);
      options.onCreated(pr, target, { ...data!.host, repo: target.repo });
    } catch (reason) {
      setError(String(reason));
      setBusy(false);
    }
  }
  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) { event.preventDefault(); void submit(); }
  }

  const title = t('createPull.title');
  return <Modal overlayClass="gg-modal-overlay" cardClass="gg-modal-card" cardId="create-pull" label={title} onEscape={busy ? undefined : onClose}>
    <h3 className="gg-modal-title"><Icon name="pulls"/>{title}{data && <span className="create-pull-host">{PROVIDERS[data.provider].name}</span>}</h3>
    {loadError !== null ? <>
      <p className="gg-form-error" role="alert">{loadError}</p>
      <div className="gg-modal-actions">
        <button type="button" className="btn-ghost" onClick={onClose}>{t('common.cancel')}</button>
        <button type="button" className="btn-primary" disabled={loading} onClick={() => setAttempt(count => count + 1)}>{t('common.retry')}</button>
      </div>
    </> : !source || !target ? <p className="hint"><span className="spinner"/> {t('common.loading')}</p>
    : <form className="gg-form" onSubmit={submit} onKeyDown={onKeyDown}>
      <div id="create-pull-route">
        <fieldset disabled={busy || writing !== null}>
          <legend>{t('createPull.from')}</legend>
          <span className="create-pull-repo" title={nameOf(source)}>{nameOf(source)}</span>
          <select id="create-pull-head" aria-label={t('createPull.fromBranch')} className="gg-modal-input" value={head} onChange={event => setHead(event.target.value)}>
            {[...new Set([options.branch, ...source.branches])].map(name => <option key={name}>{name}</option>)}
          </select>
        </fieldset>
        <Icon name="right"/>
        <fieldset disabled={busy || writing !== null}>
          <legend>{t('createPull.into')}</legend>
          {data.targets.length > 1
            ? <select id="create-pull-repo" aria-label={t('createPull.intoRepo')} className="gg-modal-input" value={index} onChange={event => setPicked({ target: Number(event.target.value) })}>
                {data.targets.map((option, at) => <option key={at} value={at}>{nameOf(option)}</option>)}
              </select>
            : <span className="create-pull-repo" title={nameOf(target)}>{nameOf(target)}</span>}
          <select id="create-pull-base" aria-label={t('createPull.intoBranch')} className="gg-modal-input" value={base} onChange={event => setPicked({ target: index, base: event.target.value })}>
            <option value="" disabled>{t('createPull.choose')}</option>
            {bases.map(name => <option key={name}>{name}</option>)}
          </select>
        </fieldset>
      </div>
      {known && (nothing || known.total > 0) && <p id="create-pull-commits" className={nothing && fetched !== 'waiting' ? 'warn' : 'hint'}>
        {!nothing ? t('createPull.commits', { n: known.total, base }) : t(fetched === 'waiting' ? 'createPull.checking' : 'createPull.noCommits', { base })}</p>}
      <div className="gg-field">
        <div id="create-pull-head-row">
          <label htmlFor="create-pull-title">{t('createPull.name')}</label>
          {replaced && writing === null && <button type="button" className="btn-ghost" onClick={() => { write(replaced); setReplaced(null); }}>{t('tabs.changes.undoWriting')}</button>}
          {ai === null ? <button type="button" className="btn-ghost" title={t('createPull.setUpAiTitle')} onClick={() => { onClose(); shell.openSettings('ai'); }}><Icon name="sparkle"/>{t('createPull.setUpAi')}</button>
            : writing !== null ? <button type="button" onClick={stopWriting}><span className="spinner"/>{t('tabs.changes.stopWriting')}</button>
            : <button type="button" title={noRange ?? t('createPull.writeTitle', { provider: ai })} disabled={busy || noRange !== null} onClick={() => void writeWithAi()}><Icon name="sparkle"/>{t('tabs.changes.write')}</button>}
        </div>
        <input id="create-pull-title" className="gg-modal-input" type="text" autoFocus autoComplete="off" placeholder={t('createPull.namePlaceholder')}
          readOnly={busy || writing !== null} value={text.title} onChange={event => write({ ...text, title: event.target.value })}/>
      </div>
      <label className="gg-field">
        <span>{t('createPull.description')}</span>
        <textarea id="create-pull-body" className="gg-modal-input" rows={9} placeholder={t('createPull.descriptionPlaceholder')}
          readOnly={busy || writing !== null} value={text.body} onChange={event => write({ ...text, body: event.target.value })}/>
      </label>
      <label className="gg-check" title={t('createPull.draftHint')}>
        <input type="checkbox" checked={draft} disabled={busy} onChange={event => setDraft(event.target.checked)}/><span>{t('createPull.draft')}</span>
      </label>
      {error !== null && <p className="gg-form-error" role="alert">{error}</p>}
      <div className="gg-modal-actions">
        <button type="button" className="btn-ghost" disabled={busy} onClick={onClose}>{t('common.cancel')}</button>
        <button type="submit" id="btn-create-pull" className="btn-primary" title={missing ?? 'Ctrl+Enter'} disabled={!ready}>{busy && <span className="spinner"/>}{t(draft ? 'createPull.createDraft' : 'createPull.create')}</button>
      </div>
    </form>}
  </Modal>;
}
