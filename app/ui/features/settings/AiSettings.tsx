import { useEffect, useState } from 'react';
import { useApp, useAppState } from '../../app/context';
import { Icon } from '../../shared/Icon';
import { confirmDialog, openForm } from '../overlays/overlays';
import { Row, Section, TextSetting } from './parts';

type Provider = { name: string; base_url: string; models: string[]; default_model: string | null; has_key: boolean;
  /** Another provider that Windows keeps the same key for. */
  shares_key_with: string | null };
type Config = { providers: Provider[]; active: string | null; commit_message_model: string | null; explain_model: string | null; user_instructions: string };
type Preset = { label: string; name: string; url: string; models: string };

// Presets only prefill the form.
const PRESETS: Preset[] = [
  { label: 'OpenAI', name: 'openai', url: 'https://api.openai.com/v1', models: 'gpt-4o-mini, gpt-4o' },
  { label: 'Ollama', name: 'ollama', url: 'http://localhost:11434/v1', models: 'llama3.1, qwen2.5-coder' },
  { label: 'LM Studio', name: 'lmstudio', url: 'http://localhost:1234/v1', models: '' },
];

export function AiSettings() {
  const { app, t } = useApp();
  // Kept by the dialogs opened from here, also when another one is chosen.
  const profile = useAppState(state => state.profile);
  const [config, setConfig] = useState<Config | null>(null);
  const run = (command: string, args?: Record<string, unknown>) => app.backend.invoke<Config>(command, { profile, ...args }).then(config => {
    setConfig(config);
    app.store.set({ ai: config.active });
  });
  const revision = useAppState(state => state.revision);
  useEffect(() => { run('ai_get_config').catch(app.fail); }, [revision]);
  if (!config) return <p className="hint">{t('common.loading')}</p>;

  const edit = (provider: Provider | null, preset?: Preset) => openForm({
    title: provider ? t('settings.aiForm.edit', { name: provider.name }) : t('settings.aiForm.add'), confirmLabel: t('common.save'),
    fields: [
      // The name identifies the provider and its stored key.
      ...(provider ? [] : [{ name: 'name', label: t('settings.aiForm.name'), value: preset?.name, placeholder: 'openai', required: true }]),
      { name: 'url', label: t('settings.aiForm.url'), value: provider?.base_url ?? preset?.url, placeholder: 'https://api.openai.com/v1', required: true },
      { name: 'models', label: t('settings.aiForm.models'), value: provider?.models.join(', ') ?? preset?.models, hint: t('settings.aiForm.modelsHint') },
      { name: 'model', label: t('settings.aiForm.defaultModel'), value: provider?.default_model ?? '' },
      { name: 'key', label: t('settings.aiForm.key'), type: 'password' as const, hint: provider?.has_key ? t('settings.aiForm.keyKept') : t('settings.aiForm.keyHint') },
    ],
    submit: async values => {
      const name = provider?.name ?? String(values.name).trim();
      if (!provider && config.providers.some(other => other.name === name)) return t('settings.aiForm.nameTaken', { name });
      const first = !config.providers.length;
      await run('ai_save_provider', {
        name, baseUrl: String(values.url).trim(), models: String(values.models).split(',').map(model => model.trim()).filter(Boolean),
        defaultModel: String(values.model).trim() || null, apiKey: String(values.key) || null,
      });
      // The only provider there is must be the one to use.
      if (first) await run('ai_set_active', { name });
      return null;
    },
  }, t);
  const remove = async (provider: Provider) => {
    if (await confirmDialog({ title: t('settings.aiForm.removeTitle', { name: provider.name }), message: provider.shares_key_with ? t('settings.aiForm.removeShared', { name: provider.shares_key_with }) : t('settings.aiForm.removeHint'), confirmLabel: t('common.remove'), danger: true }, t)) {
      run('ai_delete_provider', { name: provider.name }).catch(app.fail);
    }
  };

  const scope = config.active ? config.providers.filter(provider => provider.name === config.active) : config.providers;
  const models = [...new Set(scope.flatMap(provider => provider.models))];
  const modelRow = (label: string, task: 'commit' | 'explain', current: string | null) => <Row label={t(label)}>
    <select value={current ?? ''} onChange={event => run('ai_set_task_model', { task, model: event.target.value || null }).catch(app.fail)}>
      <option value="">{t('settings.ai.providerDefault')}</option>
      {models.map(model => <option key={model}>{model}</option>)}
      {current && !models.includes(current) && <option value={current}>{t('settings.ai.customModel', { model: current })}</option>}
    </select>
  </Row>;

  return <>
    <Section title={t('settings.ai.providers')} hint={t('settings.ai.byokHint')}>
      {config.providers.map(provider => <div className="set-card" key={provider.name}>
        <div className="set-card-main"><strong>{provider.name}</strong><span className="hint">{provider.base_url}</span>
          {provider.shares_key_with && <span className="set-warning">{t('settings.ai.sharesKey', { name: provider.shares_key_with })}</span>}</div>
        {provider.has_key && <span className="badge">{t('settings.ai.keyStored')}</span>}
        <button onClick={() => void edit(provider)}>{t('common.edit')}</button>
        <button className="icon-btn" title={t('common.remove')} aria-label={t('common.remove')} onClick={() => void remove(provider)}><Icon name="trash"/></button>
      </div>)}
      <div className="set-actions">
        <button onClick={() => void edit(null)}>{t('settings.aiForm.add')}</button>
        <span className="hint">{t('settings.aiForm.presets')}</span>
        {PRESETS.map(preset => <button key={preset.name} className="btn-ghost" onClick={() => void edit(null, preset)}>{preset.label}</button>)}
      </div>
    </Section>
    <Section title={t('settings.ai.usage')}>
      <Row label={t('settings.aiGeneral.active')}>
        <select value={config.active ?? ''} onChange={event => run('ai_set_active', { name: event.target.value || null }).catch(app.fail)}>
          <option value="">{t('settings.ai.noneDisabled')}</option>
          {config.providers.map(provider => <option key={provider.name}>{provider.name}</option>)}
        </select>
      </Row>
      {modelRow('settings.aiGeneral.commitModel', 'commit', config.commit_message_model)}
      {modelRow('settings.aiGeneral.explainModel', 'explain', config.explain_model)}
      <Row label={t('settings.aiGeneral.instructions')}>
        <TextSetting multiline label={t('settings.aiGeneral.instructions')} value={config.user_instructions} placeholder={t('settings.aiGeneral.instructionsPlaceholder')}
          onSave={instructions => { run('ai_set_instructions', { instructions }).catch(app.fail); }}/>
      </Row>
    </Section>
  </>;
}
