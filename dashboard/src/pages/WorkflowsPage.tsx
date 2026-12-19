import { useEffect, useMemo, useState } from 'react';
import { Link, useSearchParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { workflowsApi, type WorkflowSummary } from '../api';
import EmptyState from '../components/EmptyState';
import { formatDate, formatInstruction } from '../utils/format';
import { recordedOutcome, stepSuccess } from '../utils/workflowStats';
import './WorkflowPages.css';

function validDate(value: string | null): string {
  if (!value || !/^\d{4}-\d{2}-\d{2}$/.test(value) || !Number.isFinite(Date.parse(value))) return '';
  return new Date(value).toISOString().slice(0, 10) === value ? value : '';
}

function localDate(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
}
function presetDates(days: number) {
  const now = new Date();
  return { from: localDate(new Date(now.getFullYear(), now.getMonth(), now.getDate() - days)), to: localDate(now) };
}

export default function WorkflowsPage() {
  const { t, i18n } = useTranslation();
  const [params, setParams] = useSearchParams();
  const [workflows, setWorkflows] = useState<WorkflowSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const query = params.get('q') ?? '';
  const outcome = ['success', 'failed', 'unknown'].includes(params.get('outcome') ?? '') ? params.get('outcome')! : 'all';
  const from = validDate(params.get('from'));
  const to = validDate(params.get('to'));
  const period = !from && !to ? 'all' : [7, 30].find(days => { const preset = presetDates(days); return from === preset.from && to === preset.to; })?.toString() ?? 'custom';
  const [draft, setDraft] = useState(query);
  useEffect(() => setDraft(query), [query]);
  useEffect(() => {
    if (draft === query) return;
    const timer = window.setTimeout(() => {
      setParams(current => { const next = new URLSearchParams(current); draft ? next.set('q', draft) : next.delete('q'); return next; }, { replace: true });
    }, 250);
    return () => window.clearTimeout(timer);
  }, [draft, query, setParams]);
  function update(values: Record<string, string>) {
    setParams(current => { const next = new URLSearchParams(current); Object.entries(values).forEach(([key, value]) => value && value !== 'all' ? next.set(key, value) : next.delete(key)); return next; });
  }
  useEffect(() => {
    let cancelled = false;
    setLoading(true); setError(false);
    workflowsApi.listWorkflows().then(items => { if (!cancelled) setWorkflows(items); }).catch(() => { if (!cancelled) setError(true); }).finally(() => { if (!cancelled) setLoading(false); });
    return () => { cancelled = true; };
  }, [attempt]);
  const filtered = useMemo(() => workflows.filter(run => {
    const date = run.start_time ? new Date(run.start_time).getTime() : NaN;
    return [run.task_name, run.task_id, run.instruction].some(value => value.toLowerCase().includes(query.trim().toLowerCase()))
      && (outcome === 'all' || recordedOutcome(run) === outcome)
      && (!from || date >= Date.parse(`${from}T00:00:00`))
      && (!to || date < Date.parse(`${to}T00:00:00`) + 86400000);
  }).sort((a, b) => Date.parse(b.start_time ?? '') - Date.parse(a.start_time ?? '')), [workflows, query, outcome, from, to]);
  const result = (run: WorkflowSummary) => run.recorded_status ? t(`status.${run.recorded_status}`, { defaultValue: run.recorded_status }) : t('common.unknown');
  const success = (run: WorkflowSummary) => stepSuccess(run, t, i18n.language);
  const runLink = (run: WorkflowSummary) => <Link className="skill-link workflows-title" state={{ workflowsSearch: params.toString() }} to={`/workflows/${encodeURIComponent(run.id)}`}>{run.task_name}</Link>;
  return <div className="page workflows-page">
    <div className="page-heading"><h1>{t('workflows.title')}</h1></div>
    {!loading && !error && <p className="text-muted">{t('workflows.scope', { count: workflows.length })}</p>}
    <section className="workflows-filters" aria-label={t('workflows.filters')}>
      <label className="control">{t('workflows.searchLabel')}<input type="search" value={draft} onChange={event => setDraft(event.target.value)} placeholder={t('workflows.searchPlaceholder')} /></label>
      <label className="control">{t('workflows.outcomeFilter')}<select value={outcome} onChange={event => update({ outcome: event.target.value })}>{['all', 'success', 'failed', 'unknown'].map(value => <option key={value} value={value}>{t(`workflows.outcome.${value}`)}</option>)}</select></label>
      <label className="control">{t('workflows.period')}<select value={period} onChange={event => update(event.target.value === 'all' ? { from: '', to: '' } : presetDates(Number(event.target.value)))}><option value="all">{t('workflows.allTime')}</option><option value="7">{t('workflows.days', { count: 7 })}</option><option value="30">{t('workflows.days', { count: 30 })}</option>{period === 'custom' && <option value="custom">{t('workflows.dateRange')}</option>}</select></label>
      <label className="control">{t('workflows.from')}<input type="date" value={from} max={to || undefined} onChange={event => update({ from: event.target.value })} /></label>
      <label className="control">{t('workflows.to')}<input type="date" value={to} min={from || undefined} onChange={event => update({ to: event.target.value })} /></label>
      <button className="btn-outline" onClick={() => { setDraft(''); setParams({}); }}>{t('workflows.resetFilters')}</button>
    </section>
    {loading && <p role="status">{t('workflows.loadingWorkflows')}</p>}
    {error && <div role="alert"><p>{t('workflows.failedToLoad')}</p><button className="btn-outline" onClick={() => setAttempt(value => value + 1)}>{t('common.retry')}</button></div>}
    {!loading && !error && <section className="panel-surface"><div className="panel-heading"><h2>{t('workflows.recordedRuns')}</h2><span role="status">{t('workflows.filteredCount', { count: filtered.length })}</span></div>
      {!filtered.length ? <EmptyState title={t('workflows.noSessions')} description={t('workflows.emptyFilters')} /> : <>
        <div className="table-scroll workflows-desktop"><table className="data-table workflows-table"><thead><tr><th>{t('dashboard.run')}</th><th>{t('workflows.recordedOutcome')}</th><th>{t('workflowDetail.started')}</th><th>{t('workflowDetail.stepsLabel')}</th><th>{t('workflows.stepSuccess')}</th></tr></thead><tbody>{filtered.map(run => <tr key={run.id}><td>{runLink(run)}<p className="workflows-preview">{formatInstruction(run.instruction, 180, t('format.noInstruction'))}</p></td><td>{result(run)}</td><td>{formatDate(run.start_time)}</td><td>{run.step_statistics?.available ? run.step_statistics.total_steps : t('workflows.noData')}</td><td>{success(run)}</td></tr>)}</tbody></table></div>
        <div className="workflows-mobile">{filtered.map(run => <article className="workflows-card" key={run.id}>{runLink(run)}<p className="workflows-preview">{formatInstruction(run.instruction, 180, t('format.noInstruction'))}</p><dl><div><dt>{t('workflows.recordedOutcome')}</dt><dd>{result(run)}</dd></div><div><dt>{t('workflowDetail.started')}</dt><dd>{formatDate(run.start_time)}</dd></div><div><dt>{t('workflowDetail.stepsLabel')}</dt><dd>{run.step_statistics?.available ? run.step_statistics.total_steps : t('workflows.noData')}</dd></div><div><dt>{t('workflows.stepSuccess')}</dt><dd>{success(run)}</dd></div></dl></article>)}</div>
      </>}
    </section>}
  </div>;
}
