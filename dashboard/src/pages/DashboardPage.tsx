import './WorkflowPages.css';
import { stepSuccess } from '../utils/workflowStats';
import { Link } from 'react-router-dom';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { overviewApi, type OverviewResponse } from '../api';
import MetricCard from '../components/MetricCard';
import EmptyState from '../components/EmptyState';
import { formatDate, formatInstruction, truncate } from '../utils/format';

export default function DashboardPage() {
  const { t, i18n } = useTranslation();
  const [data, setData] = useState<OverviewResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let cancelled = false;
    setRefreshing(true);
    // Fetch both snapshot and explicit health check; only replace a complete snapshot.
    Promise.all([overviewApi.getOverview(), overviewApi.getHealth()]).then(([value, health]) => {
      if (!cancelled) { setData({ ...value, health }); setError(null); }
    }).catch(() => { if (!cancelled) setError(t('dashboard.refreshFailed')); })
      .finally(() => { if (!cancelled) setRefreshing(false); });
    return () => { cancelled = true; };
  }, [attempt, t]);
  const checkedAt = data?.health.checked_at ? Date.parse(data.health.checked_at) : NaN;
  const stale = Number.isFinite(checkedAt) && Date.now() - checkedAt > 300000;
  const checkedLabel = Number.isFinite(checkedAt) ? t('dashboard.checkedAt', { date: new Intl.DateTimeFormat(i18n.language, { dateStyle: 'medium', timeStyle: 'medium' }).format(checkedAt) }) : t('dashboard.unknownCheckTime');
  if (!data) return <div className="page dashboard-page" aria-busy={refreshing}>{error ? <div role="alert">{error}<button className="btn-outline" onClick={() => setAttempt(value => value + 1)}>{t('common.retry')}</button></div> : <p role="status">{t('dashboard.loadingDashboard')}</p>}</div>;
  return (
    <div className="page dashboard-page" aria-busy={refreshing}>
      <div className="page-heading"><h1>{t('dashboard.title')}</h1><button className="btn-outline" disabled={refreshing} onClick={() => setAttempt(value => value + 1)}>{t(refreshing ? 'dashboard.refreshing' : 'dashboard.refresh')}</button></div>
      <div className="dashboard-freshness" role="status">{Number.isFinite(checkedAt) && <span>{checkedLabel}</span>}<strong>{error ? t('dashboard.refreshFailed') : stale ? t('dashboard.stale') : Number.isFinite(checkedAt) ? t(`status.${data.health.status}`, { defaultValue: data.health.status }) : t('dashboard.unknownCheckTime')}</strong></div>
      <section className="metrics-row" aria-label={t('dashboard.metrics')}>
        <MetricCard label={t('dashboard.totalSkills')} value={data.skills.summary.total_skills_all} hint={t('dashboard.libraryPopulation', { count: data.skills.summary.total_classes })} />
        <MetricCard label={t('dashboard.avgSkillScore')} value={data.skills.average_score.toFixed(1)} hint={t('dashboard.scorePopulation', { scored: data.skills.summary.scored_skills, total: data.skills.summary.total_skills_all })} />
        <MetricCard label={t('dashboard.workflowSessions')} value={data.workflows.total} hint={t('dashboard.recordedUnder', { location: t('dashboard.workspace') })} />
        <MetricCard label={t('workflows.stepSuccess')} value={data.workflows.measured_count > 0 && data.workflows.average_step_success_rate !== null ? new Intl.NumberFormat(i18n.language, { style: 'percent', maximumFractionDigits: 1 }).format(data.workflows.average_step_success_rate) : t('workflows.noData')} hint={t('dashboard.measuredRuns', { count: data.workflows.measured_count })} />
      </section>
      <section className="dashboard-definitions" aria-label={t('dashboard.metricDefinitions')}>
        <p>{t('dashboard.scoreDefinition')}</p>
        <p>{t('dashboard.unscoredSkills', { count: Math.max(0, data.skills.summary.total_skills_all - data.skills.summary.scored_skills) })}</p>
        <p>{t('dashboard.effectiveDefinition', { completed: data.skills.summary.total_completions, uses: data.skills.summary.total_uses })}</p>
      </section>
      <section className="panel-surface">
        <div className="panel-heading"><div><h2>{t('dashboard.topScoredSkills')}</h2></div><Link to="/skills">{t('dashboard.viewSkills')} ↗</Link></div>
        {!data.skills.top.length ? <EmptyState title={t('dashboard.noSkillsYet')} description={t('dashboard.noSkillsDesc')} /> : <div className="table-scroll"><table className="data-table"><thead><tr><th>{t('skills.skill')}</th><th className="secondary-column">{t('skills.selections')}</th><th className="number">{t('common.score')}</th></tr></thead><tbody>
          {data.skills.top.map(skill => <tr key={skill.skill_id}><td><Link className="skill-link" to={`/skills/${encodeURIComponent(skill.skill_id)}`}>{skill.name}</Link><div className="table-description">{truncate(skill.description || t('common.noDescription'), 110)}</div></td><td className="secondary-column font-mono">{skill.total_selections}</td><td className="number text-primary">{skill.score.toFixed(1)}</td></tr>)}
        </tbody></table></div>}
      </section>
      <div className="overview-secondary">
        <section className="panel-surface"><div className="panel-heading"><div><h2>{t('dashboard.recentSessions')}</h2></div><Link to="/workflows">{t('dashboard.viewRuns')} ↗</Link></div>
          {!data.workflows.recent.length ? <EmptyState title={t('dashboard.noWorkflowSessions')} description={t('dashboard.noWorkflowDesc')} /> : <div className="table-scroll"><table className="data-table"><thead><tr><th>{t('dashboard.run')}</th><th className="number">{t('workflows.stepSuccess')}</th></tr></thead><tbody>{data.workflows.recent.map(run => <tr key={run.id}><td><Link className="skill-link" to={`/workflows/${encodeURIComponent(run.id)}`}>{run.task_name}</Link><p className="table-description">{formatInstruction(run.instruction, 100, t('format.noInstruction'))}</p><p className="table-description">{formatDate(run.start_time)} · {run.step_statistics?.available ? t('common.steps', { count: run.step_statistics.total_steps }) : t('workflows.noData')} · {t('common.agentActions', { count: run.agent_action_count })}</p></td><td className="number">{stepSuccess(run, t, i18n.language)}</td></tr>)}</tbody></table></div>}
        </section>
        <section className="panel-surface"><div className="panel-heading"><div><h2>{t('dashboard.runtimeSnapshot')}</h2></div></div><dl className="health-grid">
          <div><dt>{t('dashboard.status')}</dt><dd>{error ? t('dashboard.refreshFailed') : stale ? t('dashboard.stale') : Number.isFinite(checkedAt) ? t(`status.${data.health.status}`, { defaultValue: data.health.status }) : t('dashboard.unknownCheckTime')}</dd></div>
          <div><dt>{t('dashboard.dbPath')}</dt><dd>{data.health.db_path}</dd></div><div><dt>{t('dashboard.evidenceDbPath')}</dt><dd>{data.health.evidence_db_path}</dd></div><div><dt>{t('dashboard.workflowCount')}</dt><dd>{data.health.workflow_count}</dd></div><div><dt>{t('dashboard.builtFrontend')}</dt><dd>{t(data.health.frontend_dist_exists ? 'common.yes' : 'common.no')}</dd></div>
        </dl></section>
      </div>
      <details className="dashboard-pipeline"><summary>{t('dashboard.pipeline')}</summary><div className="pipeline">{data.pipeline.map(stage => <div key={stage.id} className="pipeline-step"><span>{t(`pipeline.${stage.id}`, { defaultValue: stage.title })}</span></div>)}</div></details>
      <section className="panel-surface"><div className="panel-heading"><h2>{t('dashboard.recentSkills')}</h2><Link to="/skills">{t('dashboard.viewSkills')} ↗</Link></div>{data.skills.recent.length ? <div className="table-scroll"><table className="data-table"><thead><tr><th>{t('skills.skill')}</th><th>{t('drawer.lastUpdated')}</th></tr></thead><tbody>{data.skills.recent.map(skill => <tr key={skill.skill_id}><td><Link className="skill-link" to={`/skills/${encodeURIComponent(skill.skill_id)}`}>{skill.name}</Link></td><td className="font-mono text-muted">{formatDate(skill.last_updated)}</td></tr>)}</tbody></table></div> : <EmptyState title={t('dashboard.noSkillsYet')} description={t('dashboard.noSkillsDesc')} />}</section>
    </div>
  );
}
