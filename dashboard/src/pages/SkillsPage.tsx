import { useEffect, useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { skillsApi, type Skill, type SkillStats } from '../api';
import SkillTrustBadge from '../components/SkillTrustBadge';
import EmptyState from '../components/EmptyState';
import MetricCard from '../components/MetricCard';
import { formatDate } from '../utils/format';
import { buildSkillClasses } from '../utils/skillClasses';

export default function SkillsPage() {
  const { t } = useTranslation();
  const [skills, setSkills] = useState<Skill[]>([]);
  const [stats, setStats] = useState<SkillStats | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [searchQuery, setSearchQuery] = useState('');
  useEffect(() => { const timer = window.setTimeout(() => setSearchQuery(query), 250); return () => window.clearTimeout(timer); }, [query]);
  const [sort, setSort] = useState<'score' | 'updated' | 'name'>('score');

  useEffect(() => {
    let cancelled = false;
    const load = async () => {
      setLoading(true);
      setError(null);
      try {
        const [skillItems, skillStats] = await Promise.all([
          skillsApi.listSkills({ activeOnly: false, sort, limit: 200, query: searchQuery }),
          skillsApi.getSkillStats(),
        ]);
        if (!cancelled) {
          setSkills(skillItems);
          setStats(skillStats);
        }
      } catch (err) {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : t('skills.failedToLoad'));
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
  }, [sort, searchQuery, t]);

  const skillClasses = useMemo(() => buildSkillClasses(skills), [skills]);

  const filteredClasses = useMemo(() => {
    const base = skillClasses;
    return [...base].sort((left, right) => {
      if (sort === 'name') {
        return left.representative.name.localeCompare(right.representative.name);
      }
      if (sort === 'updated') {
        return Date.parse(right.latest_updated) - Date.parse(left.latest_updated);
      }
      return right.best_score - left.best_score;
    });
  }, [skillClasses, sort]);

  const totalActiveVersions = useMemo(
    () => skillClasses.reduce((sum, skillClass) => sum + skillClass.active_count, 0),
    [skillClasses],
  );

  const averageBestScore = useMemo(() => {
    if (skillClasses.length === 0) {
      return 0;
    }
    return skillClasses.reduce((sum, skillClass) => sum + skillClass.best_score, 0) / skillClasses.length;
  }, [skillClasses]);

  return (
    <div className="page">
      <div className="page-heading"><div><div className="eyebrow">RustSpace / {t('nav.skills')}</div><h1>{t('skills.title')}</h1></div></div>
      <div className="skill-tools" role="search">
        <label className="control search">{t('skills.searchLabel')}<input type="search" value={query} onChange={event => setQuery(event.target.value)} placeholder={t('skills.searchPlaceholder')} /></label>
        <label className="control">{t('skills.sortLabel')}<select value={sort} onChange={event => setSort(event.target.value as typeof sort)}><option value="score">{t('skills.sortByScore')}</option><option value="updated">{t('skills.sortByUpdated')}</option><option value="name">{t('skills.sortByName')}</option></select></label>
      </div>
      <p className="text-xs text-muted">{t('skills.loadedScope')}</p>
      {stats ? (
        <section className="metrics-row">
          <MetricCard label={t('skills.loadedClassesLabel')} value={skillClasses.length} hint={t('skills.versionsHint', { count: stats.total_skills_all })} />
          <MetricCard label={t('skills.activeVersions')} value={totalActiveVersions} hint={t('skills.withActivity', { count: stats.skills_with_activity })} />
          <MetricCard label={t('skills.avgBestScore')} value={averageBestScore.toFixed(1)} hint={t('skills.bestNodeScoreHint')} />
          <MetricCard label={t('skills.selections')} value={stats.total_selections} hint={t('skills.completionsHint', { count: stats.total_completions })} />
        </section>
      ) : null}

      {loading ? <div className="text-sm text-muted">{t('skills.loadingSkills')}</div> : null}
      {error ? <div className="text-sm text-danger">{error}</div> : null}

      {!loading && !error && filteredClasses.length === 0 ? (
        <EmptyState title={t('skills.noSkillsMatch')} description={t(query.trim() ? 'skills.emptySearchDesc' : 'skills.noSkillsMatchDesc')} />
      ) : null}

      {!loading && !error && filteredClasses.length > 0 ? (
        <section className="panel-surface">
          <div className="panel-heading"><h2>{t('skills.catalog')}</h2><span className="text-xs text-muted font-mono">{t('skills.loadedClasses', { count: filteredClasses.length })}</span></div>
          <div className="table-scroll"><table className="data-table skills-table"><thead><tr><th>{t('skills.skill')}</th><th>{t('skillDetail.versions')}</th><th className="secondary-column">{t('skills.selections')}</th><th className="secondary-column">{t('drawer.lastUpdated')}</th><th className="number">{t('skills.bestScore')}</th></tr></thead><tbody>
          {filteredClasses.map(skillClass => <tr key={skillClass.class_id}>
            <td><Link className="skill-link" to={`/skills/${encodeURIComponent(skillClass.representative.skill_id)}`}>{skillClass.representative.name}</Link><p className="table-description" title={skillClass.representative.description || undefined}>{skillClass.representative.description || t('skills.noClassDescription')}</p><div className="flex flex-wrap gap-1 mt-2">{skillClass.versions.every(version => version.trust_state === skillClass.representative.trust_state) && <SkillTrustBadge skill={{ trust_state: skillClass.representative.trust_state }} />}{[...skillClass.origins, ...skillClass.tags.slice(0, 5)].map((tag, index) => <span className="tag" key={`${tag}-${index}`}>{tag}</span>)}{skillClass.tags.length > 5 && <span className="tag">{t('common.tags', { count: skillClass.tags.length - 5 })}</span>}</div></td>
            <td className="skills-versions"><span className="skills-desktop-versions font-mono">{skillClass.version_count}</span><div className="skills-desktop-versions text-xs text-muted mt-1">{t('skills.active', { count: skillClass.active_count })}</div><span className="skills-mobile-meta">{t('skills.cardVersions', { count: skillClass.version_count, active: skillClass.active_count })}</span></td>
            <td className="secondary-column font-mono">{skillClass.total_selections}</td><td className="secondary-column font-mono text-xs text-muted">{formatDate(skillClass.latest_updated)}</td><td className="number text-primary">{skillClass.best_score.toFixed(1)}</td>
          </tr>)}
          </tbody></table></div>
        </section>
      ) : null}
    </div>
  );
}
