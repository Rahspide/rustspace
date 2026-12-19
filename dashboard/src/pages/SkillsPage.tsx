import { useEffect, useRef, useState } from 'react';
import { Link, useLocation, useSearchParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { skillsApi, type SkillClassPage, type SkillStats } from '../api';
import SkillTrustBadge from '../components/SkillTrustBadge';
import EmptyState from '../components/EmptyState';
import { formatDate } from '../utils/format';
import './Skills.css';

export default function SkillsPage() {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const location = useLocation();
  const q = params.get('q') ?? '';
  const sort = ['score', 'updated', 'name'].includes(params.get('sort') ?? '') ? params.get('sort') as 'score' | 'updated' | 'name' : 'score';
  const rawPage = Number(params.get('page'));
  const page = Number.isSafeInteger(rawPage) && rawPage > 0 ? rawPage : 1;
  const [query, setQuery] = useState(q);
  const [data, setData] = useState<SkillClassPage | null>(null);
  const [stats, setStats] = useState<SkillStats | null>(null);
  const [statsError, setStatsError] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const [retry, setRetry] = useState(0);
  const restored = useRef('');
  useEffect(() => setQuery(q), [q]);
  const update = (nextQ: string, nextSort: string, nextPage: number, replace = false) => {
    setParams({ ...(nextQ ? { q: nextQ } : {}), sort: nextSort, page: String(nextPage) }, { replace });
  };
  useEffect(() => {
    if (query === q) return;
    const timer = window.setTimeout(() => update(query, sort, 1, true), 250);
    return () => window.clearTimeout(timer);
  }, [query, q, sort]);
  useEffect(() => {
    let ignore = false;
    skillsApi.getSkillStats().then(value => { if (!ignore) { setStats(value); setStatsError(false); } }).catch(() => { if (!ignore) setStatsError(true); });
    return () => { ignore = true; };
  }, [retry]);
  useEffect(() => {
    let ignore = false;
    setLoading(true); setError(false);
    skillsApi.listSkillClasses({ query: q, sort, limit: 25, offset: (page - 1) * 25 }).then(value => {
      if (!ignore) { setData(value); setLoading(false); }
    }).catch(() => { if (!ignore) { setError(true); setLoading(false); } });
    return () => { ignore = true; };
  }, [q, sort, page, retry]);
  useEffect(() => {
    if (loading || error || restored.current === location.key) return;
    restored.current = location.key;
    try {
      const saved = sessionStorage.getItem(`skills:${location.key}:${location.search}`);
      if (saved) {
        const { y, id } = JSON.parse(saved);
        if (typeof id === 'string' && Number.isFinite(y)) requestAnimationFrame(() => { document.getElementById(id)?.focus({ preventScroll: true }); window.scrollTo(0, y); });
      }
    } catch { /* Navigation still works when storage is disabled. */ }
  }, [loading, error, location.key, location.search]);
  const savePosition = (id: string) => {
    try { sessionStorage.setItem(`skills:${location.key}:${location.search}`, JSON.stringify({ y: window.scrollY, id })); } catch { /* Storage is optional. */ }
  };
  const summary = stats ? [
    ['skills.totalClasses', stats.total_classes], ['skills.libraryVersions', stats.total_skills_all],
    ['skills.scoredSkills', stats.scored_skills], ['skills.activityVersions', stats.skills_with_activity],
    ['skills.selections', stats.total_selections], ['skills.libraryCompletions', stats.total_completions],
  ] as const : [];
  return <div className="page skills-page">
    <h1>{t('skills.title')}</h1>
    <section className="panel-surface skills-library" aria-labelledby="skills-library-title">
      <h2 id="skills-library-title">{t('skills.librarySummary')}</h2>
      {stats ? <dl>{summary.map(([label, value]) => <div key={label}><dt>{t(label)}</dt><dd>{value.toLocaleString()}</dd></div>)}</dl> : statsError ? <div role="alert"><p>{t('skills.failedToLoad')}</p><button className="btn-outline" onClick={() => setRetry(value => value + 1)}>{t('common.retry')}</button></div> : <p role="status">{t('skills.loadingSkills')}</p>}
    </section>
    <div className="skill-tools" role="search">
      <label className="control search">{t('skills.searchLabel')}<input type="search" value={query} onChange={event => setQuery(event.target.value)} placeholder={t('skills.searchPlaceholder')} /></label>
      <label className="control">{t('skills.sortLabel')}<select value={sort} onChange={event => { setQuery(q); update(q, event.target.value, 1); }}><option value="score">{t('skills.sortByScore')}</option><option value="updated">{t('skills.sortByUpdated')}</option><option value="name">{t('skills.sortByName')}</option></select></label>
    </div>
    <section className="panel-surface skills-results" aria-busy={loading}>
      <div className="panel-heading"><div><h2>{t('skills.searchResults')}</h2><p>{q ? t('skills.queryScope', { query: q }) : t('skills.allClasses')} · {t(`skills.${sort === 'score' ? 'sortByScore' : sort === 'updated' ? 'sortByUpdated' : 'sortByName'}`)}</p></div>{!loading && !error && data && <span role="status">{t('skills.resultCount', { count: data.total })}</span>}</div>
      {loading ? <p className="skills-message" role="status">{t('skills.loadingSkills')}</p> : error ? <div className="skills-message" role="alert"><p>{t('skills.failedToLoad')}</p><button className="btn-outline" onClick={() => setRetry(value => value + 1)}>{t('common.retry')}</button></div> : data && <>
        {data.items.length === 0 ? <><EmptyState title={t('skills.noSkillsMatch')} description={t(q ? 'skills.emptySearchDesc' : 'skills.noSkillsMatchDesc')} />{q && <button className="btn-outline" onClick={() => { setQuery(''); update('', sort, 1); }}>{t('skills.resetFilters')}</button>}</> :
          <table className="data-table skills-table"><thead><tr><th>{t('skills.skill')}</th><th>{t('skillDetail.versions')}</th><th className="skills-secondary">{t('skills.selections')}</th><th className="skills-secondary">{t('drawer.lastUpdated')}</th><th>{t('skills.bestScore')}</th></tr></thead><tbody>{data.items.map(item => {
            const id = `skill-${item.class_id}`;
            return <tr key={item.class_id}><td><div className="skills-name"><Link id={id} className="skill-link" to={`/skills/${encodeURIComponent(item.representative.skill_id)}`} state={{ skillsReturn: `/skills${location.search}`, skillsReturnKey: location.key, skillsReturnIndex: window.history.state?.idx }} onClick={() => savePosition(id)}>{item.representative.name}</Link>{item.trust_uniform && <SkillTrustBadge skill={item.representative} />}</div><p className="table-description">{item.representative.description || t('skills.noClassDescription')}</p></td><td><span className="font-mono">{item.version_count}</span><span className="skills-active">{t('skills.active', { count: item.active_count })}</span></td><td className="skills-secondary font-mono">{item.total_selections}</td><td className="skills-secondary">{formatDate(item.latest_updated)}</td><td className="skills-score"><span className="skills-mobile-label">{t('skills.bestScore')}: </span>{item.best_score.toFixed(1)}</td></tr>;
          })}</tbody></table>}
        <nav className="skills-pagination" aria-label={t('skills.pagination')}><p>{t('skills.pageRange', { start: data.count ? data.offset + 1 : 0, end: data.offset + data.count, total: data.total })}</p><div><button className="btn-outline" disabled={page === 1} onClick={() => update(q, sort, page - 1)}>{t('skills.previous')}</button><span>{page}</span><button className="btn-outline" disabled={data.offset + data.count >= data.total} onClick={() => update(q, sort, page + 1)}>{t('skills.next')}</button></div></nav>
      </>}
    </section>
  </div>;
}
