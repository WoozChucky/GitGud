import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { useApp, useAppState } from '../../app/context';
import { EmptyState } from '../../shared/EmptyState';
import { Icon, type IconName } from '../../shared/Icon';
import { toRepo, type Repo } from './library';

type Group = { name: 'favorites' | 'recent' | 'discovered'; icon: IconName; repos: Repo[] };

/** Every repository of the profile, plus the ones found next to them. Typing
 * filters; arrows and Enter pick. */
export function RepoFinder({ autoFocus = false }: { autoFocus?: boolean }) {
  const { app, t } = useApp();
  const library = useAppState(state => state.library);
  const profile = useAppState(state => state.profile);
  const [query, setQuery] = useState('');
  const [cursor, setCursor] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const text = query.trim().toLowerCase();

  // Known repositories change where to look, so look again every time.
  useEffect(() => { void app.findRepos(); }, [profile]);

  const groups = useMemo(() => {
    const seen = new Set<string>();
    // A repository appears once, in the most telling group.
    const fresh = (repos: Repo[]) => repos.filter(repo => {
      const key = repo.path.toLowerCase();
      if (seen.has(key)) return false;
      seen.add(key);
      return !text || text.split(/\s+/).every(word => (repo.name + ' ' + repo.path).toLowerCase().includes(word));
    });
    const all: Group[] = [
      { name: 'favorites', icon: 'star', repos: fresh(library.favorites.map(toRepo)) },
      { name: 'recent', icon: 'folder', repos: fresh(library.recent.map(toRepo)) },
      { name: 'discovered', icon: 'search', repos: fresh(library.discovered ?? []) },
    ];
    return all.filter(group => group.repos.length);
  }, [library, text]);
  const flat = groups.flatMap(group => group.repos);
  // A pasted path can be opened even when the lookup never saw it. It comes
  // last: a path being typed usually narrows down the list.
  const typed = query.trim();
  const isPath = /^([a-z]:[\\/]|[\\/~])/i.test(typed) && !flat.some(repo => repo.path === typed);
  const choices = [...flat.map(repo => repo.path), ...(isPath ? [typed] : [])];
  const selected = Math.min(cursor, choices.length - 1);

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      const next = Math.max(0, Math.min(choices.length - 1, selected + (event.key === 'ArrowDown' ? 1 : -1)));
      setCursor(next);
      list.current?.querySelectorAll('.repo-item, .repo-path-open')[next]?.scrollIntoView({ block: 'nearest' });
    } else if (event.key === 'Enter') {
      if (choices[selected]) void app.openRepo(choices[selected]);
    } else if (event.key === 'Escape' && query) {
      event.stopPropagation();
      setQuery('');
    }
  }

  let index = -1;
  return <div className="repo-finder">
    <div className="repo-search"><Icon name="search"/>
      <input type="text" autoFocus={autoFocus} data-autofocus={autoFocus || undefined} spellCheck={false} autoComplete="off" placeholder={t('welcome.searchPh')} aria-label={t('welcome.searchPh')}
        value={query} onChange={event => { setQuery(event.target.value); setCursor(0); }} onKeyDown={onKeyDown}/>
    </div>
    <div className="repo-list" ref={list}>
      {groups.map(group => <section key={group.name}>
        <h3>{t('mgmt.' + group.name)}<span>{group.repos.length}</span></h3>
        {group.repos.map(repo => {
          const position = ++index;
          const favorite = group.name === 'favorites';
          return <div key={repo.path} className={'repo-item' + (position === selected && text ? ' selected' : '')} title={repo.path}>
            <button className="repo-open" onClick={() => void app.openRepo(repo.path)}>
              <Icon name={group.icon}/><span className="repo-item-name">{repo.name}</span><span className="repo-item-path">{repo.path}</span>
            </button>
            {group.name === 'recent' && <button className="icon-btn" title={t('mgmt.removeRecentTitle')} aria-label={t('mgmt.removeRecentTitle')} onClick={() => void app.changeSaved('remove_recent', { path: repo.path })}><Icon name="cross"/></button>}
            <button className={'icon-btn star' + (favorite ? ' on' : '')} title={t(favorite ? 'mgmt.unstarTitle' : 'mgmt.starTitle')} aria-label={t(favorite ? 'mgmt.unstarTitle' : 'mgmt.starTitle')} aria-pressed={favorite}
              onClick={() => void app.setFavorite(repo.path, !favorite)}><Icon name="star"/></button>
          </div>;
        })}
      </section>)}
      {isPath && <button className={'repo-path-open' + (selected === flat.length ? ' selected' : '')} onClick={() => void app.openRepo(typed)}>{t('repoDialog.openPath', { path: typed })}</button>}
      {!flat.length && !isPath && library.discovered !== null && (text
        ? <EmptyState icon="search" title={t('empty.searchTitle')} hint={t('empty.searchHint')} compact/>
        : <EmptyState icon="folder" title={t('empty.noReposTitle')} hint={t('empty.noReposHint')}/>)}
      {library.discovered === null && <p className="repo-looking"><span className="spinner"/>{t('repoDialog.looking')}</p>}
    </div>
  </div>;
}
