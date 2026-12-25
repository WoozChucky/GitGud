import { useEffect, useState } from 'react';
import { useApp, useAppState } from '../../app/context';
import { LANGUAGES } from '../../app/i18n';
import type { InterfaceName } from '../../app/interfaces';
import { useStore } from '../../app/store';
import { Icon } from '../../shared/Icon';
import { useAsync } from '../../shared/useAsync';
import { Check, Row, Section, TextSetting } from './parts';

export function GeneralSettings() {
  const { app, t } = useApp();
  const ui = useAppState(state => state.ui)!;
  const { version, update, downloading } = useAppState(state => state);
  const [checking, setChecking] = useState(false);
  async function check() {
    setChecking(true);
    await app.checkForUpdates(true);
    setChecking(false);
  }
  return <>
    <Section title={t('settings.general.language')}>
      <Row label={t('settings.general.language')} hint={t('settings.general.languageHint')}>
        <select value={ui.locale ?? ''} onChange={event => void app.updateUi(next => { next.locale = event.target.value || null; })}>
          <option value="">{t('settings.general.languageAuto')}</option>{Object.entries(LANGUAGES).map(([code, name]) => <option key={code} value={code} lang={code}>{name}</option>)}
        </select>
      </Row>
      <InterfaceSetting/>
    </Section>
    <Section title={t('settings.general.sync')} hint={t('settings.general.syncHint')}>
      <Row label={t('settings.general.syncEvery')}>
        <select value={ui.sync.minutes} onChange={event => void app.updateUi(next => { next.sync.minutes = Number(event.target.value); })}>
          {[...new Set([1, 2, 5, 10, 15, 30, 60, ui.sync.minutes])].filter(Boolean).sort((a, b) => a - b).map(minutes =>
            <option key={minutes} value={minutes}>{minutes === 1 ? t('settings.general.syncMinute') : t('settings.general.syncMinutes', { n: minutes })}</option>)}
          <option value={0}>{t('settings.general.syncNever')}</option>
        </select>
      </Row>
    </Section>
    <Section title={t('notices.title')} hint={t(ui.sync.minutes ? 'settings.general.notifyHint' : 'settings.general.notifyOff')}>
      {(['commits', 'pulls', 'issues'] as const).map(kind => <Check key={kind} label={t('settings.general.notify.' + kind)} checked={ui.notify[kind]}
        onChange={checked => void app.updateUi(next => { next.notify[kind] = checked; })}/>)}
    </Section>
    <Section title={t('settings.edit.display')}>
      <Row label={t('settings.edit.authorDate')}>
        <select value={ui.display.author_date} onChange={event => void app.updateUi(next => { next.display.author_date = event.target.value; })}>
          <option value="relative">{t('settings.edit.authorDateRelative')}</option><option value="absolute">{t('settings.edit.authorDateAbsolute')}</option>
        </select>
      </Row>
      <Check label={t('settings.edit.graphAvatars')} checked={ui.display.graph_avatars} onChange={checked => void app.updateUi(next => { next.display.graph_avatars = checked; })}/>
    </Section>
    <Section title={t('settings.general.updates')} hint={t('settings.general.updateSourceHint')}>
      <div className="set-actions">
        <button disabled={checking} onClick={() => void check()}>{t('settings.general.checkForUpdates')}</button>
        {update ? <>
          <button className="btn-primary" disabled={downloading !== null} onClick={() => void app.installUpdate()}>
            {downloading !== null ? t('settings.general.downloading', { percent: downloading }) : t(update.installable ? 'settings.general.install' : 'settings.general.download', { version: update.version })}</button>
          {update.installable && <button onClick={() => app.commands.openWeb(update.url)}>{t('settings.general.releaseNotes')}</button>}
        </>
          : version && <span className="hint">{t('settings.general.updateUpToDate', { version })}</span>}
      </div>
    </Section>
    <Section title={t('settings.general.problems')} hint={t('settings.general.problemsHint')}>
      <div className="set-actions"><button onClick={() => void app.backend.invoke('open_problem_log').catch(app.fail)}>{t('settings.general.openProblems')}</button></div>
    </Section>
  </>;
}

/** Which interface GitGud has from now on; nothing to choose without native. */
function InterfaceSetting() {
  const { app, t } = useApp();
  const known = useStore(app.interfaces.store, state => state.known);
  useEffect(() => { void app.interfaces.look(); }, []);
  if (!known?.installed) return null;
  const change = async (to: InterfaceName) => {
    const restarts = to !== known.running;
    if (restarts && !await app.commands.confirm({ title: t('interface.askTitle'), message: t('interface.askText'), confirmLabel: t('interface.restart') })) return;
    await app.interfaces.change(to);
  };
  // Chosen, but this one opened instead.
  const failed = known.chosen !== known.running && known.failure;
  return <>
    <Row label={t('interface.title')} hint={t('interface.hint')}>
      <select value={known.chosen} onChange={event => void change(event.target.value as InterfaceName)}>
        <option value="web">{t('interface.web')}</option><option value="native">{t('interface.native')}</option>
      </select>
    </Row>
    {failed && <div className="set-actions"><button onClick={() => void change(known.chosen)}>{t('common.retry')}</button><span className="hint">{t('interface.failed', { reason: failed })}</span></div>}
  </>;
}

const CONFIRMATIONS = [
  ['delete_remote_force', 'settings.edit.confirmForceDelete'], ['detached_head_commit', 'settings.edit.confirmDetached'],
  ['amend', 'settings.edit.confirmAmend'], ['default_branch_commit', 'settings.edit.confirmDefaultBranch'],
] as const;

export function EditSettings() {
  const { app, t } = useApp();
  const ui = useAppState(state => state.ui)!;
  return <Section title={t('settings.edit.confirmBefore')}>
    {CONFIRMATIONS.map(([key, label]) => <Check key={key} label={t(label)} checked={ui.confirm[key]} onChange={checked => void app.updateUi(next => { next.confirm[key] = checked; })}/>)}
  </Section>;
}

type Shells = { default: string | null; candidates: Array<{ program: string; label: string; on_path: boolean }> };

export function ToolSettings() {
  const { app, t } = useApp();
  const ui = useAppState(state => state.ui)!;
  const { data: shells } = useAsync(() => app.backend.invoke<Shells>('list_shells'), []);
  const { data: editor } = useAsync(() => app.backend.invoke<string | null>('resolve_editor'), [ui.external_editor]);
  const [customShell, setCustomShell] = useState(false);
  const shell = ui.terminal_shell;
  const known = shells?.candidates.some(candidate => candidate.program === shell);
  const custom = customShell || (!!shell && !!shells && !known);
  const editors = ui.editor_profiles;
  // The new row only reaches the settings once it has some content.
  const [adding, setAdding] = useState(false);
  const setEditors = (change: (list: typeof editors) => typeof editors) => void app.updateUi(next => {
    next.editor_profiles = change(next.editor_profiles).filter(profile => profile.name || profile.program);
  });
  const rows = adding ? [...editors, { name: '', program: '' }] : editors;
  const edit = (index: number, patch: Partial<(typeof editors)[number]>) => {
    if (index === editors.length) setAdding(false);
    setEditors(list => index < list.length ? list.map((item, position) => position === index ? { ...item, ...patch } : item) : [...list, { name: '', program: '', ...patch }]);
  };
  const swap = (index: number, other: number) => setEditors(list => {
    const next = [...list];
    [next[index], next[other]] = [next[other], next[index]];
    return next;
  });
  return <>
    <Section title={t('settings.tools.terminal')} hint={t('settings.tools.shellStaticHint')}>
      <Row label={t('settings.tools.shell')} hint={shell ? undefined : t('settings.tools.shellAutoHint')}>
        <select value={custom ? '__custom' : shell ?? ''} onChange={event => {
          const { value } = event.target;
          setCustomShell(value === '__custom');
          if (value !== '__custom') void app.updateUi(next => { next.terminal_shell = value || null; });
        }}>
          <option value="">{shells?.default ? t('settings.tools.autoDetectedWith', { program: shells.default }) : t('settings.tools.autoDetected')}</option>
          {shells?.candidates.map(({ program, label, on_path }) => <option key={program} value={program}>{label}{on_path ? '' : ' ' + t('settings.tools.notFound')}</option>)}
          <option value="__custom">{t('settings.tools.custom')}</option>
        </select>
      </Row>
      {custom && <Row label={t('settings.tools.program')}><TextSetting label={t('settings.tools.program')} value={known ? '' : shell ?? ''} placeholder={t('settings.tools.shellPlaceholder')}
        onSave={value => { setCustomShell(false); void app.updateUi(next => { next.terminal_shell = value || null; }); }}/></Row>}
    </Section>
    <Section title={t('settings.tools.externalEditor')}>
      <Row label={t('settings.tools.program')} hint={ui.external_editor ? undefined : t(editor === 'code' ? 'settings.tools.editorAutoFound' : 'settings.tools.editorAutoMissing')}>
        <TextSetting label={t('settings.tools.externalEditor')} value={ui.external_editor ?? ''} placeholder={t('settings.tools.editorPlaceholder')} onSave={value => void app.updateUi(next => { next.external_editor = value || null; })}/>
      </Row>
      <h3>{t('settings.tools.namedEditors')}</h3><p className="hint">{t('settings.tools.namedEditorsHint')}</p>
      {rows.map((profile, index) => <div className="set-inline" key={index}>
        <TextSetting label={t('settings.tools.editorNamePlaceholder')} value={profile.name} placeholder={t('settings.tools.editorNamePlaceholder')} onSave={name => edit(index, { name })}/>
        <TextSetting label={t('settings.tools.program')} value={profile.program} placeholder={t('settings.tools.editorProgramPlaceholder')} onSave={program => edit(index, { program })}/>
        <button className="icon-btn" title={t('settings.tools.moveUp')} aria-label={t('settings.tools.moveUp')} disabled={index === 0 || index >= editors.length} onClick={() => swap(index, index - 1)}><Icon name="up"/></button>
        <button className="icon-btn" title={t('settings.tools.moveDown')} aria-label={t('settings.tools.moveDown')} disabled={index >= editors.length - 1} onClick={() => swap(index, index + 1)}><Icon name="down"/></button>
        <button className="icon-btn" title={t('common.remove')} aria-label={t('common.remove')} onClick={() => index === editors.length ? setAdding(false) : setEditors(list => list.filter((_, position) => position !== index))}><Icon name="cross"/></button>
      </div>)}
      <div className="set-actions"><button disabled={adding} onClick={() => setAdding(true)}>{t('settings.tools.addEditor')}</button></div>
    </Section>
    <Section title={t('settings.tools.mergeDiff')} hint={t('settings.tools.toolsHint')}>
      {([['merge_tool', 'settings.tools.mergeTool'], ['diff_tool', 'settings.tools.diffTool']] as const).map(([key, label]) => <Row key={key} label={t(label)}>
        <TextSetting label={t(label)} value={ui.tools[key] ?? ''} placeholder={t('settings.tools.toolPlaceholder')} onSave={value => void app.updateUi(next => { next.tools[key] = value || null; })}/>
      </Row>)}
    </Section>
  </>;
}
