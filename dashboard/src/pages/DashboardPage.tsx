import { Link } from 'react-router-dom';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { overviewApi, type OverviewResponse } from '../api';
import MetricCard from '../components/MetricCard';
import EmptyState from '../components/EmptyState';
import { formatDate, formatInstruction, formatPercent, truncate } from '../utils/format';

export default function DashboardPage() {
  const { t } = useTranslation();
  const [data, setData] = useState<OverviewResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    overviewApi.getOverview().then(value => { if (!cancelled) setData(value); }).catch(err => { if (!cancelled) setError(err instanceof Error ? err.message : t('dashboard.failedToLoad')); });
    return () => { cancelled = true; };
  }, [t]);
  if (error) return <div className="page text-danger" role="alert">{error}</div>;
  if (!data) return <div className="page text-muted" role="status">{t('dashboard.loadingDashboard')}</div>;
  return (
    <div className="page">
      <div className="page-heading"><div><div className="eyebrow">RustSpace / {t('dashboard.workspace')}</div><h1>{t('dashboard.title')}</h1></div><span className="status text-primary">{t(`status.${data.health.status}`, { defaultValue: data.health.status })}</span></div>
      <section className="pipeline" aria-label={t('dashboard.pipeline')}>
        {data.pipeline.map((stage, index) => <div key={stage.id} className="pipeline-step" title={stage.description}><b>{String(index + 1).padStart(2, '0')}</b><span>{t(`pipeline.${stage.id}`, { defaultValue: stage.title })}</span></div>)}
      </section>
      <section className="metrics-row" aria-label={t('dashboard.metrics')}>
        <MetricCard label={t('dashboard.totalSkills')} value={data.skills.summary.total_skills_all} hint={t('dashboard.activeHint', { count: data.skills.summary.total_skills })} />
        <MetricCard label={t('dashboard.avgSkillScore')} value={data.skills.average_score.toFixed(1)} hint={t('dashboard.avgScoreHint')} />
        <MetricCard label={t('dashboard.workflowSessions')} value={data.workflows.total} hint={t('dashboard.recordedUnder', { location: t('dashboard.workspace') })} />
        <MetricCard label={t('dashboard.workflowSuccess')} value={`${data.workflows.average_success_rate.toFixed(1)}%`} hint={t('dashboard.avgSuccessHint')} />
      </section>
      <section className="panel-surface">
        <div className="panel-heading"><div><div className="eyebrow">01 / {t('dashboard.skillsSection')}</div><h2>{t('dashboard.topScoredSkills')}</h2></div><Link to="/skills">{t('dashboard.viewSkills')} ↗</Link></div>
        {!data.skills.top.length ? <EmptyState title={t('dashboard.noSkillsYet')} description={t('dashboard.noSkillsDesc')} /> : <div className="table-scroll"><table className="data-table"><thead><tr><th>{t('skills.skill')}</th><th className="secondary-column">{t('skills.selections')}</th><th className="secondary-column">{t('drawer.effectiveRate')}</th><th className="number">{t('common.score')}</th></tr></thead><tbody>
          {data.skills.top.map(skill => <tr key={skill.skill_id}><td><Link className="skill-link" to={`/skills/${encodeURIComponent(skill.skill_id)}`}>{skill.name}</Link><div className="table-description">{truncate(skill.description || t('common.noDescription'), 110)}</div></td><td className="secondary-column font-mono">{skill.total_selections}</td><td className="secondary-column font-mono">{formatPercent(skill.effective_rate)}</td><td className="number text-primary">{skill.score.toFixed(1)}</td></tr>)}
        </tbody></table></div>}
      </section>
      <div className="overview-secondary">
        <section className="panel-surface"><div className="panel-heading"><div><div className="eyebrow">02 / {t('dashboard.workflowsSection')}</div><h2>{t('dashboard.recentSessions')}</h2></div><Link to="/workflows">{t('dashboard.viewRuns')} ↗</Link></div>
          {!data.workflows.recent.length ? <EmptyState title={t('dashboard.noWorkflowSessions')} description={t('dashboard.noWorkflowDesc')} /> : <div className="table-scroll"><table className="data-table"><thead><tr><th>{t('dashboard.run')}</th><th className="number">{t('common.success')}</th></tr></thead><tbody>{data.workflows.recent.map(run => <tr key={run.id}><td><Link className="skill-link" to={`/workflows/${encodeURIComponent(run.id)}`}>{run.task_name}</Link><p className="table-description">{formatInstruction(run.instruction, 100, t('format.noInstruction'))}</p><p className="table-description">{formatDate(run.start_time)} · {t('common.steps', { count: run.total_steps })} · {t('common.agentActions', { count: run.agent_action_count })}</p></td><td className="number">{(run.success_rate * 100).toFixed(1)}%</td></tr>)}</tbody></table></div>}
        </section>
        <section className="panel-surface"><div className="panel-heading"><div><div className="eyebrow">03 / {t('dashboard.health')}</div><h2>{t('dashboard.runtimeSnapshot')}</h2></div></div><dl className="health-grid">
          <div><dt>{t('dashboard.status')}</dt><dd className="status">{t(`status.${data.health.status}`, { defaultValue: data.health.status })}</dd></div>
          <div><dt>{t('dashboard.dbPath')}</dt><dd>{data.health.db_path}</dd></div><div><dt>{t('dashboard.evidenceDbPath')}</dt><dd>{data.health.evidence_db_path}</dd></div><div><dt>{t('dashboard.workflowCount')}</dt><dd>{data.health.workflow_count}</dd></div><div><dt>{t('dashboard.builtFrontend')}</dt><dd>{t(data.health.frontend_dist_exists ? 'common.yes' : 'common.no')}</dd></div>
        </dl></section>
      </div>
      <section className="panel-surface"><div className="panel-heading"><h2>{t('dashboard.recentSkills')}</h2><Link to="/skills">{t('dashboard.viewSkills')} ↗</Link></div>{data.skills.recent.length ? <div className="table-scroll"><table className="data-table"><thead><tr><th>{t('skills.skill')}</th><th>{t('drawer.lastUpdated')}</th></tr></thead><tbody>{data.skills.recent.map(skill => <tr key={skill.skill_id}><td><Link className="skill-link" to={`/skills/${encodeURIComponent(skill.skill_id)}`}>{skill.name}</Link></td><td className="font-mono text-muted">{formatDate(skill.last_updated)}</td></tr>)}</tbody></table></div> : <EmptyState title={t('dashboard.noSkillsYet')} description={t('dashboard.noSkillsDesc')} />}</section>
    </div>
  );
}
