import { useEffect, useState } from 'react';
import { isAxiosError } from 'axios';
import { useTranslation } from 'react-i18next';
import { curatorApi, type CuratorSettings as Settings } from '../api/curator';

// Keep provider defaults aligned with scripts/install.sh; local URLs target the container host.
const PRESETS = [
  ['openai', 'OpenAI', 'openai', 'https://api.openai.com/v1', 'gpt-6.3-astra'],
  ['anthropic', 'Anthropic', 'anthropic', 'https://api.anthropic.com/v1', 'claude-sonnet-4.6'],
  ['gemini', 'Google Gemini', 'openai', 'https://generativelanguage.googleapis.com/v1beta/openai', 'gemini-3.8-flash'],
  ['mistral', 'Mistral', 'openai', 'https://api.mistral.ai/openai/v1', 'mistral-small-latest'],
  ['deepseek', 'DeepSeek', 'openai', 'https://api.deepseek.com', 'deepseek-flash'],
  ['openrouter', 'OpenRouter', 'openai', 'https://openrouter.ai/api/v1', 'anthropic/claude-sonnet-4.5'],
  ['groq', 'Groq', 'openai', 'https://api.groq.com/openai/v1', 'openai/gpt-oss-120b'],
  ['xai', 'xAI', 'openai', 'https://api.x.ai/v1', 'grok-4.7'],
  ['together', 'Together', 'openai', 'https://api.together.ai/v1', 'MiniMaxAI/MiniMax-M3.1-Flash'],
  ['fireworks', 'Fireworks', 'openai', 'https://api.fireworks.ai/inference/v1', 'accounts/fireworks/models/glm-5p3-flash'],
  ['ollama', 'Ollama', 'openai', 'http://host.docker.internal:11434/v1', ''],
  ['lmstudio', 'LM Studio', 'openai', 'http://host.docker.internal:1234/v1', ''],
  ['vllm', 'vLLM', 'openai', 'http://host.docker.internal:8000/v1', ''],
  ['llamacpp', 'llama.cpp server', 'openai', 'http://host.docker.internal:8080/v1', ''],
] as const;

function normalize(value: Partial<Settings>): Settings {
  return {
    provider: value.provider ?? null,
    protocol: value.protocol === 'anthropic' ? 'anthropic' : 'openai',
    url: value.url ?? '', model: value.model ?? '',
    key_configured: value.key_configured ?? false,
    trust_semantic: value.trust_semantic ?? true,
    trust_simulate: value.trust_simulate ?? false,
  };
}

export default function CuratorSettings() {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [baseline, setBaseline] = useState<Settings | null>(null);
  const [resets, setResets] = useState<{ url?: boolean; model?: boolean }>({});
  const [key, setKey] = useState('');
  const [clearKey, setClearKey] = useState(false);
  const [busy, setBusy] = useState<'load' | 'save' | 'test' | null>('load');
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<{ key: string; latency?: number } | null>(null);
  const dirty = JSON.stringify(settings) !== JSON.stringify(baseline) || key.length > 0 || clearKey || !!resets.url || !!resets.model;
  const urlChanged = !!resets.url || settings?.url !== baseline?.url;
  const needsKey = urlChanged && !key.trim() && !clearKey;

  const failure = (err: unknown, fallback: string) => {
    // Never echo server errors while submitting a key: an upstream error may contain it.
    const data = isAxiosError(err) ? err.response?.data : null;
    const message = typeof data?.error === 'string' ? data.error : data?.message;
    setError(message === 'key_required_for_new_url' ? t('curator.newUrlKeyHint') : key ? t(fallback) : typeof message === 'string' ? message : t(fallback));
  };
  const load = async () => {
    setBusy('load'); setError(null);
    try {
      const next = normalize(await curatorApi.get());
      setSettings(next); setBaseline(next);
    } catch (err) { failure(err, 'curator.loadError'); }
    finally { setBusy(null); }
  };
  useEffect(() => { void load(); }, []);

  const change = (values: Partial<Settings>) => {
    setResets(current => ({ ...current, ...('url' in values ? { url: false } : {}), ...('model' in values ? { model: false } : {}) }));
    setSettings(current => current ? { ...current, ...values } : current);
    setStatus(null); setError(null);
  };
  const save = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!settings || !baseline || busy || !dirty || needsKey) return;
    setBusy('save'); setError(null); setStatus(null);
    try {
      const patch: Parameters<typeof curatorApi.save>[0] = {};
      for (const field of ['provider', 'protocol', 'url', 'model', 'trust_semantic', 'trust_simulate'] as const) {
        if (settings[field] !== baseline[field]) Object.assign(patch, { [field]: settings[field] });
      }
      if (resets.url) patch.url = null;
      if (resets.model) patch.model = null;
      if (clearKey) patch.clear_key = true;
      else if (key.trim()) patch.key = key;
      const response = await curatorApi.save(patch);
      // A reset resolves against the environment; reload its effective value.
      setKey('');
      const next = normalize(resets.url || resets.model ? await curatorApi.get() : response);
      setResets({});
      setSettings(next); setBaseline(next); setKey(''); setClearKey(false);
      setStatus({ key: 'curator.saved' });
    } catch (err) { failure(err, 'curator.saveError'); }
    finally { setBusy(null); }
  };
  const test = async () => {
    setBusy('test'); setError(null); setStatus(null);
    try {
      const result = await curatorApi.test();
      if (result.ok) setStatus({ key: 'curator.testSuccess', latency: result.latency_ms });
      else setError(result.error || t('curator.testError'));
    } catch (err) { failure(err, 'curator.testError'); }
    finally { setBusy(null); }
  };

  return (
    <section className="panel-surface p-4 space-y-4" aria-labelledby="curator-title" aria-busy={!!busy}>
      <div><h2 id="curator-title">{t('curator.title')}</h2><p className="text-xs text-muted mt-1">{t('curator.description')}</p></div>
      {!settings ? <div className="text-sm text-muted">{busy ? t('common.loading') : <button className="btn-outline-ink" onClick={() => void load()}>{t('common.retry')}</button>}</div> : (
        <form onSubmit={event => void save(event)} className="space-y-4">
          <fieldset disabled={!!busy} className="min-w-0 space-y-4 disabled:opacity-60">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <label className="control min-w-0">{t('curator.provider')}
                <select aria-label={t('curator.provider')} value={settings.provider ?? ''} onChange={event => {
                  const preset = PRESETS.find(item => item[0] === event.target.value);
                  change(preset ? { provider: preset[0], protocol: preset[2], url: preset[3], model: preset[4] } : { provider: event.target.value });
                }}>
                  {settings.provider === null ? <option value="">{t('curator.fromEnv')}</option> : null}
                  {settings.provider && settings.provider !== 'custom' && !PRESETS.some(item => item[0] === settings.provider) ? <option value={settings.provider}>{settings.provider}</option> : null}
                  {PRESETS.map(item => <option key={item[0]} value={item[0]}>{item[1]}</option>)}
                  <option value="custom">{t('curator.custom')}</option>
                </select>
              </label>
              {(['model', 'url'] as const).map(field => <div key={field} className="min-w-0 space-y-1">
                <label className="control min-w-0">{t(`curator.${field}`)}<input required={!resets[field]} disabled={resets[field]} type={field === 'url' ? 'url' : 'text'} pattern={field === 'url' ? 'https?://.+' : undefined} value={settings[field]} onChange={event => change({ [field]: event.target.value })} aria-describedby={field === 'url' ? 'curator-local-hint' : undefined} /></label>
                <button type="button" className="btn-outline-ink" onClick={() => { setResets(current => ({ ...current, [field]: !current[field] })); setStatus(null); setError(null); }}>{t(resets[field] ? 'curator.undoReset' : 'curator.resetEnv')}<span className="sr-only">: {t(`curator.${field}`)}</span></button>
                {resets[field] ? <p className="text-xs text-muted">{t('curator.resetPending')}</p> : null}
              </div>)}
              <label className="control min-w-0">{t('curator.protocol')}<select value={settings.protocol} onChange={event => change({ protocol: event.target.value as Settings['protocol'] })}><option value="openai">OpenAI</option><option value="anthropic">Anthropic</option></select></label>
            </div>
            <p id="curator-local-hint" className="text-xs text-muted">{t('curator.localHint')}</p>
            <div className="space-y-2">
              <label className="control min-w-0">{t('curator.apiKey')}<input type="password" autoComplete="new-password" spellCheck={false} disabled={clearKey} value={key} placeholder={t(settings.key_configured && !clearKey ? 'curator.keyConfigured' : 'curator.keyUnused')} aria-describedby="curator-key-hint" onChange={event => { setKey(event.target.value); setStatus(null); setError(null); }} /></label>
              {settings.key_configured ? <p className="text-xs text-muted">{t('curator.keyConfigured')}</p> : null}
              <button type="button" className="btn-outline-ink" aria-pressed={clearKey} onClick={() => { setClearKey(!clearKey); setKey(''); setStatus(null); setError(null); }}>{t(clearKey ? 'curator.undoClear' : 'curator.clearKey')}</button>
              {clearKey ? <p className="text-xs text-danger">{t('curator.clearPending')}</p> : null}
              <p id="curator-key-hint" className="text-xs text-muted">{t('curator.keyHint')}</p>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              {(['trust_semantic', 'trust_simulate'] as const).map(field => <label key={field} className="flex items-start gap-3 text-sm cursor-pointer"><input type="checkbox" className="mt-1 shrink-0" checked={settings[field]} onChange={event => change({ [field]: event.target.checked })} /><span><span className="font-semibold">{t(`curator.${field}`)}</span><span className="block text-xs text-muted mt-1">{t(`curator.${field}Hint`)}</span></span></label>)}
            </div>
          </fieldset>
          {needsKey ? <p className="text-sm text-danger" role="note">{t('curator.newUrlKeyHint')}</p> : null}
          <div className="flex flex-wrap gap-3 items-center">
            <button type="submit" className="btn-primary disabled:opacity-50" disabled={!!busy || !dirty || needsKey}>{t(busy === 'save' ? 'curator.saving' : 'curator.save')}</button>
            <button type="button" className="btn-outline-ink disabled:opacity-50" disabled={!!busy || dirty} onClick={() => void test()}>{busy === 'test' ? <span className="inline-block h-3 w-3 mr-2 rounded-full border-2 border-current border-t-transparent animate-spin motion-reduce:animate-none" aria-hidden="true" /> : null}{t(busy === 'test' ? 'curator.testing' : 'curator.test')}</button>
            <span className="text-xs text-muted">{t(dirty ? 'curator.saveFirst' : 'curator.testHint')}</span>
          </div>
        </form>
      )}
      <div role={error ? 'alert' : 'status'} className={`text-sm break-words ${error ? 'text-danger' : 'text-accent'}`}>
        {error || (status ? t(status.key, { latency: status.latency ?? '—' }) : '')}
      </div>
    </section>
  );
}
