import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useBlocker } from 'react-router-dom';
import { isAxiosError } from 'axios';
import { useTranslation } from 'react-i18next';
import { curatorApi, type CuratorSettings as Settings, type CuratorField } from '../api/curator';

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
    overrides: { provider: false, protocol: false, url: false, model: false, key: false, trust_semantic: false, trust_simulate: false, ...value.overrides },
    provider: value.provider ?? null,
    protocol: value.protocol === 'anthropic' ? 'anthropic' : 'openai',
    url: value.url ?? '', model: value.model ?? '',
    key_configured: value.key_configured ?? false,
    trust_semantic: value.trust_semantic ?? true,
    trust_simulate: value.trust_simulate ?? false,
  };
}

export default function CuratorSettings({ onSummary }: { onSummary?: (value: string) => void }) {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [baseline, setBaseline] = useState<Settings | null>(null);
  const [resets, setResets] = useState<Partial<Record<CuratorField, boolean>>>({});
  const [key, setKey] = useState('');
  const [clearKey, setClearKey] = useState(false);
  const [busy, setBusy] = useState<'load' | 'save' | 'test' | null>('load');
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<{ key: string; latency?: number } | null>(null);
  const dirty = JSON.stringify(settings) !== JSON.stringify(baseline) || key.length > 0 || clearKey || Object.values(resets).some(Boolean);
  const warning = useRef<HTMLDialogElement>(null);
  const blocker = useBlocker(({ currentLocation, nextLocation }) => dirty && currentLocation.pathname !== nextLocation.pathname);
  const cancel = () => {
    setSettings(baseline); setResets({}); setKey(''); setClearKey(false); setStatus(null); setError(null);
  };
  useEffect(() => {
    const beforeUnload = (event: BeforeUnloadEvent) => { if (dirty) { event.preventDefault(); event.returnValue = ''; } };
    window.addEventListener('beforeunload', beforeUnload);
    return () => window.removeEventListener('beforeunload', beforeUnload);
  }, [dirty]);
  useEffect(() => {
    if (blocker.state === 'blocked') warning.current?.showModal();
    else warning.current?.close();
  }, [blocker.state]);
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
      onSummary?.(`${next.provider || t('curator.fromEnv')} · ${next.model || t('common.none')}`);
    } catch (err) { failure(err, 'curator.loadError'); onSummary?.(t('curator.loadError')); }
    finally { setBusy(null); }
  };
  useEffect(() => { void load(); }, []);

  const change = (values: Partial<Settings>) => {
    setResets(current => ({ ...current, ...Object.fromEntries(Object.keys(values).map(field => [field, false])) }));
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
      for (const field of ['provider', 'protocol', 'url', 'model'] as const) {
        if (resets[field]) patch[field] = null;
      }
      if (clearKey) patch.clear_key = true;
      else if (key.trim()) patch.key = key;
      const response = await curatorApi.save(patch);
      // A reset resolves against the environment; reload its effective value.
      setKey('');
      const next = normalize(Object.values(resets).some(Boolean) ? await curatorApi.get() : response);
      setResets({});
      setSettings(next); setBaseline(next); setKey(''); setClearKey(false);
      setStatus({ key: 'curator.saved' });
      onSummary?.(`${next.provider || t('curator.fromEnv')} · ${next.model || t('common.none')}`);
    } catch (err) { failure(err, 'curator.saveError'); }
    finally { setBusy(null); }
  };
  const test = async () => {
    setBusy('test'); setError(null); setStatus(null);
    try {
      const result = await curatorApi.test();
      if (result.ok) { setStatus({ key: 'curator.testSuccess', latency: result.latency_ms }); onSummary?.(t('curator.testSuccess', { latency: result.latency_ms })); }
      else { setError(result.error || t('curator.testError')); onSummary?.(t('curator.testError')); }
    } catch (err) { failure(err, 'curator.testError'); onSummary?.(t('curator.testError')); }
    finally { setBusy(null); }
  };

  return (
    <>
    {createPortal(<dialog ref={warning} className="modal" aria-labelledby="curator-unsaved" onCancel={() => blocker.state === 'blocked' && blocker.reset()}>
      <h2 id="curator-unsaved">{t('curator.unsavedChanges')}</h2><p className="mt-3">{t('curator.unsavedHint')}</p>
      <div className="flex flex-wrap gap-3 mt-6"><button autoFocus type="button" className="btn-primary" onClick={() => blocker.state === 'blocked' && blocker.reset()}>{t('curator.continueEditing')}</button><button type="button" className="btn-outline-ink" onClick={() => { cancel(); if (blocker.state === 'blocked') blocker.proceed(); }}>{t('curator.discardChanges')}</button></div>
    </dialog>, document.body)}
    <section className="panel-surface p-4 space-y-3" aria-labelledby="curator-title" aria-busy={!!busy}>
      <div><h2 id="curator-title">{t('curator.title')}</h2><p className="text-xs text-muted mt-1">{t('curator.description')}</p></div>
      {!settings ? <div className="text-sm text-muted">{busy ? t('common.loading') : <button className="btn-outline-ink" onClick={() => void load()}>{t('common.retry')}</button>}</div> : (
        <form onSubmit={event => void save(event)} className="space-y-3">
          <fieldset disabled={!!busy} className="min-w-0 space-y-2 disabled:opacity-60">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-2">
              {(['provider', 'protocol', 'model', 'url'] as const).map(field => (
                <div key={field} className={`curator-field curator-field-${field} min-w-0`}>
                  <div className="curator-field-heading flex items-baseline justify-between gap-2 min-h-5 mb-1">
                    <label className="text-xs text-muted" htmlFor={`curator-${field}`}>{t(`curator.${field}`)}</label>
                    {settings.overrides?.[field] || settings[field] !== baseline?.[field] || resets[field] ? (
                      <button type="button" className="curator-utility" aria-label={`${t(resets[field] ? 'curator.undoReset' : 'curator.resetEnv')}: ${t(`curator.${field}`)}`} onClick={() => { setResets(current => ({ ...current, [field]: !current[field] })); setStatus(null); setError(null); }}>{t(resets[field] ? 'curator.undoReset' : 'curator.resetEnv')}</button>
                    ) : null}
                  </div>
                  <div className="control">
                    {field === 'provider' ? (
                      <select id="curator-provider" disabled={resets.provider} value={settings.provider ?? ''} onChange={event => {
                        if (!event.target.value) { setResets(current => ({ ...current, provider: true })); setStatus(null); return; }
                        const preset = PRESETS.find(item => item[0] === event.target.value);
                        change(preset ? { provider: preset[0], protocol: preset[2], url: preset[3], model: preset[4] } : { provider: event.target.value });
                      }}>
                        <option value="">{t('curator.fromEnv')}</option>
                        {settings.provider && settings.provider !== 'custom' && !PRESETS.some(item => item[0] === settings.provider) ? <option value={settings.provider}>{settings.provider}</option> : null}
                        {PRESETS.map(item => <option key={item[0]} value={item[0]}>{item[1]}</option>)}
                        <option value="custom">{t('curator.custom')}</option>
                      </select>
                    ) : field === 'protocol' ? (
                      <select id="curator-protocol" disabled={resets.protocol} value={settings.protocol} onChange={event => change({ protocol: event.target.value as Settings['protocol'] })}><option value="openai">OpenAI</option><option value="anthropic">Anthropic</option></select>
                    ) : (
                      <input id={`curator-${field}`} required={!resets[field]} disabled={resets[field]} type={field === 'url' ? 'url' : 'text'} pattern={field === 'url' ? 'https?://.+' : undefined} value={settings[field]} onChange={event => change({ [field]: event.target.value })} aria-describedby={field === 'url' ? 'curator-local-hint' : undefined} />
                    )}
                  </div>
                  {resets[field] ? <p className="text-xs text-muted mt-1">{t('curator.resetPending')}</p> : null}
                </div>
              ))}
            </div>
            <p id="curator-local-hint" className="text-xs text-muted">{t('curator.localHint')}</p>
            <div>
              <div className="flex items-baseline justify-between gap-2 mb-1">
                <label htmlFor="curator-key" className="text-xs text-muted">{t('curator.apiKey')}</label>
                <button type="button" className="btn-outline-ink curator-key-toggle" aria-describedby="curator-key-status curator-key-hint" aria-pressed={clearKey} onClick={() => { setClearKey(!clearKey); setKey(''); setStatus(null); setError(null); }}>{t('curator.keyDisabled')}</button>
              </div>
              <div className="control"><input id="curator-key" type="password" autoComplete="new-password" spellCheck={false} disabled={clearKey} value={key} placeholder={t(clearKey ? 'curator.keyPendingPlaceholder' : 'curator.keyPlaceholder')} aria-describedby="curator-key-status curator-key-hint" onChange={event => { setKey(event.target.value); setStatus(null); setError(null); }} /></div>
              <p id="curator-key-status" className={`text-xs mt-1 ${clearKey ? 'text-danger' : 'text-muted'}`}>{t(clearKey ? 'curator.clearPending' : settings.key_configured ? 'curator.keyConfigured' : 'curator.keyUnused')}</p>
              <p id="curator-key-hint" className="text-xs text-muted mt-1">{t('curator.keyHint')}</p>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              {(['trust_semantic', 'trust_simulate'] as const).map(field => <label key={field} className="flex items-start gap-3 text-sm cursor-pointer"><input type="checkbox" className="mt-1 shrink-0" checked={settings[field]} onChange={event => change({ [field]: event.target.checked })} /><span><span className="font-semibold">{t(`curator.${field}`)}</span><span className="block text-xs text-muted mt-1">{t(`curator.${field}Hint`)}</span></span></label>)}
            </div>
          </fieldset>
          {needsKey ? <p className="text-sm text-danger" role="note">{t('curator.newUrlKeyHint')}</p> : null}
          <div className="flex flex-wrap gap-2 items-center">
            <button type="submit" className="btn-primary disabled:opacity-50" disabled={!!busy || !dirty || needsKey}>{t(busy === 'save' ? 'curator.saving' : 'curator.save')}</button>
            <button type="button" className="btn-outline-ink disabled:opacity-50" disabled={!!busy || !dirty} onClick={cancel}>{t('curator.cancelChanges')}</button>
            <button type="button" className="btn-outline-ink disabled:opacity-50" aria-describedby="curator-test-hint" disabled={!!busy || dirty} onClick={() => void test()}>{busy === 'test' ? <span className="inline-block h-3 w-3 mr-2 rounded-full border-2 border-current border-t-transparent animate-spin motion-reduce:animate-none" aria-hidden="true" /> : null}{t(busy === 'test' ? 'curator.testing' : 'curator.test')}</button>
            <span id="curator-test-hint" className="basis-full sm:basis-auto text-xs text-muted">{t(dirty ? 'curator.saveFirst' : 'curator.testHint')}</span>
          </div>
        </form>
      )}
      <div role={error ? 'alert' : 'status'} className={`text-sm break-words ${error ? 'text-danger' : 'text-accent'}`}>
        {error || (status ? t(status.key, { latency: status.latency ?? '—' }) : '')}
      </div>
    </section>
    </>
  );
}
