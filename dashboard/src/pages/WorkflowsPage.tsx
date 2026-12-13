import { useEffect, useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { workflowsApi, type WorkflowSummary } from '../api';
import MetricCard from '../components/MetricCard';
import EmptyState from '../components/EmptyState';
import { formatDate, formatInstruction } from '../utils/format';

export default function WorkflowsPage() {
  const { t } = useTranslation();
  const [workflows, setWorkflows] = useState<WorkflowSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState('');

  useEffect(() => {
    let cancelled = false;
    const load = async () => {
      setLoading(true);
      setError(null);
      try {
        const items = await workflowsApi.listWorkflows();
        if (!cancelled) {
          setWorkflows(items);
        }
      } catch (err) {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : t('workflows.failedToLoad'));
        }
      } finally {
        if (!cancelled) {
          setLoading(false);
        }
      }
    };
    void load();
    return () => {
      cancelled = true;
    };
  }, [t]);

  const filtered = useMemo(() => {
    const normalized = query.trim().toLowerCase();
    const list = normalized
      ? workflows.filter((workflow) =>
          workflow.task_name.toLowerCase().includes(normalized) ||
          workflow.task_id.toLowerCase().includes(normalized) ||
          workflow.instruction.toLowerCase().includes(normalized),
        )
      : [...workflows];
    return list.sort((a, b) => new Date(b.start_time ?? 0).getTime() - new Date(a.start_time ?? 0).getTime());
  }, [query, workflows]);

  const averageSuccess = workflows.length > 0
    ? ((workflows.reduce((sum, item) => sum + item.success_rate, 0) / workflows.length) * 100).toFixed(1)
    : '0.0';

  return (
    <div className="page">
      <div className="page-heading"><div><div className="eyebrow">RustSpace / {t('nav.workflows')}</div><h1>{t('workflows.title')}</h1></div></div>
      <section className="metrics-row run-metrics">
        <MetricCard label={t('workflows.workflowSessions')} value={workflows.length} hint={t('workflows.scannedFrom')} />
        <MetricCard label={t('workflows.averageSuccess')} value={`${averageSuccess}%`} hint={t('workflows.meanSuccessRate')} />
      </section>
      <label className="control search">{t('workflows.searchLabel')}<input type="search" value={query} onChange={event => setQuery(event.target.value)} placeholder={t('workflows.searchPlaceholder')} /></label>
      {loading ? <div className="text-sm text-muted">{t('workflows.loadingWorkflows')}</div> : null}
      {error ? <div className="text-sm text-danger">{error}</div> : null}

      {!loading && !error && filtered.length === 0 ? (
        <EmptyState title={t('workflows.noSessions')} description={t('workflows.noSessionsDesc')} />
      ) : null}

      {!loading && !error && filtered.length > 0 ? (
        <section className="panel-surface"><div className="panel-heading"><h2>{t('workflows.recordedRuns')}</h2><span className="text-xs text-muted">{t('workflows.filteredCount', { count: filtered.length })}</span></div><div className="table-scroll"><table className="data-table"><thead><tr><th>{t('dashboard.run')}</th><th>{t('agentTrace.status')}</th><th className="secondary-column">{t('workflowDetail.started')}</th><th className="secondary-column">{t('workflowDetail.stepsLabel')}</th><th className="number">{t('common.success')}</th></tr></thead><tbody>
          {filtered.map(workflow => <tr key={workflow.id}><td><Link className="skill-link" to={`/workflows/${encodeURIComponent(workflow.id)}`}>{workflow.task_name}</Link>{workflow.instruction.trim().replace(/\s+/g, ' ').toLocaleLowerCase() !== workflow.task_name.trim().replace(/\s+/g, ' ').toLocaleLowerCase() && <p className="table-description">{formatInstruction(workflow.instruction, 220, t('format.noInstruction'))}</p>}<div className="flex flex-wrap gap-1 mt-2">{workflow.selected_skills.slice(0,3).map((id,index) => <Link key={`${id}-${index}`} to={`/skills/${encodeURIComponent(id)}`} className="tag font-mono break-all">{id}</Link>)}{workflow.selected_skills.length > 3 && <span className="tag">{t('workflows.more', { count: workflow.selected_skills.length - 3 })}</span>}</div></td><td><span className="status">{t(`status.${workflow.status}`, { defaultValue: workflow.status })}</span></td><td className="secondary-column font-mono text-xs">{formatDate(workflow.start_time)}</td><td className="secondary-column font-mono">{workflow.total_steps}</td><td className="number text-primary">{(workflow.success_rate * 100).toFixed(1)}%</td></tr>)}
        </tbody></table></div></section>
      ) : null}
    </div>
  );
}
