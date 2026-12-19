import { isAxiosError } from 'axios';
import { useEffect, useMemo, useRef, useState } from 'react';
import { Link, useSearchParams, useParams, useLocation, useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { skillsApi, type SkillDetail, type SkillLineage } from '../api';
import SkillTrustBadge from '../components/SkillTrustBadge';
import EmptyState from '../components/EmptyState';
import MetricCard from '../components/MetricCard';
import SkillEvolutionGraph from '../components/skill-detail/SkillEvolutionGraph';
import SkillVersionDrawer from '../components/skill-detail/SkillVersionDrawer';
import SkillVersionFilterBar from '../components/skill-detail/SkillVersionFilterBar';
import { useSkillEvolutionGraphData } from '../hooks/useSkillEvolutionGraphData';
import DiffViewer from '../components/skill-detail/DiffViewer';
import { parseDiff } from '../utils/diffParser';
import { formatDate } from '../utils/format';

const DRAWER_ANIMATION_DURATION_MS = 300;

export default function SkillDetailPage() {
  const { t } = useTranslation();
  const { skillId = '' } = useParams();
  const location = useLocation();
  const navigate = useNavigate();
  const returnToSkills = (event: React.MouseEvent<HTMLAnchorElement>) => {
    const index = location.state?.skillsReturnIndex;
    const current = window.history.state?.idx;
    if (!event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey && location.state?.skillsReturnKey && Number.isInteger(index) && Number.isInteger(current) && current > index) { event.preventDefault(); navigate(index - current); }
  };
  const returnTo = typeof location.state?.skillsReturn === 'string' && /^\/skills(?:\?|$)/.test(location.state.skillsReturn) ? location.state.skillsReturn : '/skills';
  const [notFound, setNotFound] = useState(false);
  const [searchParams, setSearchParams] = useSearchParams();
  const [skillClass, setSkillClass] = useState<SkillDetail | null>(null);
  const [lineageGraph, setLineageGraph] = useState<SkillLineage | null>(null);
  const [retry, setRetry] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [selectedVersion, setSelectedVersion] = useState<SkillDetail | null>(null);
  const [drawerVersion, setDrawerVersion] = useState<SkillDetail | null>(null);
  const [drawerLoading, setDrawerLoading] = useState(false);
  const [drawerError, setDrawerError] = useState<string | null>(null);
  const [drawerNotFound, setDrawerNotFound] = useState(false);
  const [drawerRetry, setDrawerRetry] = useState(0);
  const [originFilter, setOriginFilter] = useState('all');
  const [tagFilter, setTagFilter] = useState('all');

  const versionTrigger = useRef<HTMLElement | null>(null);
  const selectedVersionId = searchParams.get('version');

  useEffect(() => {
    let cancelled = false;
    const load = async () => {
      setLoading(true);
      setError(null);
      setNotFound(false);
      setSkillClass(null);
      setLineageGraph(null);
      try {
        const [detail, lineage] = await Promise.all([
          skillsApi.getSkill(skillId),
          skillsApi.getLineage(skillId).catch(() => { throw new Error('lineage-load-failed'); }),
        ]);
        if (!cancelled) {
          setSkillClass(detail);
          setLineageGraph(lineage);
        }
      } catch (err) {
        if (!cancelled) {
          setNotFound(isAxiosError(err) && err.response?.status === 404);
          setError(t(isAxiosError(err) && err.response?.status === 404 ? 'skillDetail.skillNotFound' : 'skillDetail.failedToLoad'));
        }
      } finally {
        if (!cancelled) {
          setLoading(false);
        }
      }
    };

    if (skillId) {
      void load();
    }

    return () => {
      cancelled = true;
    };
  }, [skillId, t, retry]);

  useEffect(() => {
    if (!selectedVersionId) {
      setDrawerLoading(false);
      versionTrigger.current?.focus();
      setSelectedVersion(null);
      setDrawerError(null);
      return;
    }

    if (skillClass && selectedVersionId === skillClass.skill_id) {
      setDrawerLoading(false);
      setSelectedVersion(skillClass);
      setDrawerError(null);
      return;
    }

    let cancelled = false;
    const loadSelectedVersion = async () => {
      setDrawerLoading(true);
      setSelectedVersion(null);
      setDrawerNotFound(false);
      setDrawerError(null);
      try {
        const detail = await skillsApi.getSkill(selectedVersionId);
        if (!cancelled) {
          setSelectedVersion(detail);
        }
      } catch (err) {
        if (!cancelled) {
          setSelectedVersion(null);
          setDrawerNotFound(isAxiosError(err) && err.response?.status === 404);
          setDrawerError(t(isAxiosError(err) && err.response?.status === 404 ? 'skillDetail.skillNotFound' : 'skillDetail.failedToLoad'));
        }
      } finally {
        if (!cancelled) {
          setDrawerLoading(false);
        }
      }
    };

    void loadSelectedVersion();
    return () => {
      cancelled = true;
    };
  }, [selectedVersionId, skillClass, t, drawerRetry]);

  useEffect(() => {
    if (selectedVersion) {
      setDrawerVersion(selectedVersion);
      return;
    }

    if (!drawerVersion) {
      return;
    }

    const timeoutId = window.setTimeout(() => {
      setDrawerVersion(null);
    }, DRAWER_ANIMATION_DURATION_MS);

    return () => {
      window.clearTimeout(timeoutId);
    };
  }, [drawerVersion, selectedVersion]);

  useEffect(() => {
    if (!lineageGraph || !selectedVersionId) {
      return;
    }
    const exists = lineageGraph.nodes.some((node) => node.skill_id === selectedVersionId);
    if (!exists && skillClass && selectedVersionId !== skillClass.skill_id) {
      const next = new URLSearchParams(searchParams);
      next.delete('version');
      setSearchParams(next, { state: location.state });
    }
  }, [lineageGraph, searchParams, selectedVersionId, setSearchParams, skillClass]);

  const alwaysVisibleSkillIds = useMemo(
    () => [skillId, selectedVersionId].filter((value): value is string => Boolean(value)),
    [selectedVersionId, skillId],
  );

  const { allOrigins, allTags, graphData } = useSkillEvolutionGraphData(
    lineageGraph,
    originFilter,
    tagFilter,
    alwaysVisibleSkillIds,
  );

  const classSummary = useMemo(() => {
    const nodes = lineageGraph?.nodes ?? [];
    if (nodes.length === 0) {
      return {
        versionCount: 0,
        activeCount: 0,
        bestScore: 0,
        averageScore: 0,
        maxGeneration: 0,
        totalSelections: 0,
        latestCreatedAt: null as string | null,
        tags: [] as string[],
        origins: [] as string[],
      };
    }

    const tags = new Set<string>();
    const origins = new Set<string>();
    let totalSelections = 0;
    let bestScore = 0;
    let maxGeneration = 0;
    let latestCreatedAt: string | null = null;

    nodes.forEach((node) => {
      node.tags.forEach((tag) => tags.add(tag));
      origins.add(node.origin);
      totalSelections += node.total_selections;
      bestScore = Math.max(bestScore, node.score);
      maxGeneration = Math.max(maxGeneration, node.generation);
      if (!latestCreatedAt || Date.parse(node.created_at) > Date.parse(latestCreatedAt)) {
        latestCreatedAt = node.created_at;
      }
    });

    return {
      versionCount: nodes.length,
      activeCount: nodes.filter((node) => node.is_active).length,
      bestScore,
      averageScore: nodes.reduce((sum, node) => sum + node.score, 0) / nodes.length,
      maxGeneration,
      totalSelections,
      latestCreatedAt,
      tags: Array.from(tags).sort(),
      origins: Array.from(origins).sort(),
    };
  }, [lineageGraph]);

  const openVersion = (nextSkillId: string) => {
    versionTrigger.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const next = new URLSearchParams(searchParams);
    next.set('version', nextSkillId);
    setSearchParams(next, { state: location.state });
  };

  const closeDrawer = () => {
    const next = new URLSearchParams(searchParams);
    next.delete('version');
    setSearchParams(next, { state: location.state });
    versionTrigger.current?.focus();
  };

  if (loading) {
    return <div className="p-6 text-sm text-muted">{t('skillDetail.loadingDetail')}</div>;
  }

  if (error || !skillClass) {
    return <div className="page"><section className="panel-surface p-6 space-y-4"><h1 className="text-xl">{t(notFound ? 'skillDetail.skillNotFound' : 'skillDetail.failedToLoad')}</h1><p role="alert" className="text-sm text-muted">{error ?? t('skillDetail.skillNotFound')}</p>{!notFound && <button type="button" className="btn-outline" onClick={() => setRetry(value => value + 1)}>{t('common.retry')}</button>} <Link className="btn-outline" to={returnTo} onClick={returnToSkills}>{t('skillDetail.backToSkills')}</Link></section></div>;
  }

  return (
    <div className="page relative skill-detail-page">
      <div className="flex items-start gap-4 flex-wrap">
        <Link to={returnTo} onClick={returnToSkills} className="skill-detail-back chip text-sm transition-colors hover:border-[color:var(--color-border-dark)] hover:text-ink">{t('skillDetail.backToSkills')}</Link>
        <div className="min-w-0">
          <h1 className="text-3xl font-bold font-mono break-all">{skillClass.name}</h1>
          <div className="text-sm text-muted mt-1">{t('skillDetail.anchoredOn', { id: skillClass.skill_id })}</div>
        </div>
      </div>

      <section className="panel-surface detail-summary p-5 space-y-4">
        <div className="flex items-start justify-between gap-6">
          <div className="space-y-3 min-w-0 flex-1">
            <div>
              <div className="text-xs uppercase tracking-[0.16em] text-muted">{t('skillDetail.skillClass')}</div>
              <h2 className="text-2xl font-bold font-serif mt-1">{t('skillDetail.evolutionOverview')}</h2>
            </div>
            <div className="flex flex-wrap gap-2 text-xs">
              <SkillTrustBadge skill={skillClass} showCounts />
              {skillClass.category?.trim() && <span className="tag px-2 py-1">{skillClass.category}</span>}
              {skillClass.visibility?.trim() && <span className="tag px-2 py-1">{skillClass.visibility}</span>}
              <span className="tag px-2 py-1">{skillClass.is_active ? t('skillDetail.activeTip') : t('skillDetail.inactiveAnchor')}</span>
              {classSummary.origins.filter(origin => origin.trim()).map((origin) => (
                <span key={origin} className="tag px-2 py-1">{origin}</span>
              ))}
              {classSummary.tags.slice(0, 8).map((tag) => (
                <span key={tag} className="tag px-2 py-1">{tag}</span>
              ))}
              {classSummary.tags.length > 8 ? (
                <span className="tag px-2 py-1">{t('common.tags', { count: classSummary.tags.length - 8 })}</span>
              ) : null}
            </div>
          </div>
          <div className="shrink-0 text-right">
            <div className="text-5xl font-semibold font-mono leading-none">{classSummary.bestScore.toFixed(1)}</div>
            <div className="text-xs uppercase tracking-[0.16em] text-muted mt-2">{t('skillDetail.bestVersionScore')}</div>
          </div>
        </div>

        <div className="grid grid-cols-2 gap-4 text-sm text-muted">
          <div>
            <div className="font-bold text-ink">{t('skillDetail.skillDirectory')}</div>
            <div className="break-all">{skillClass.skill_dir || t('common.unavailable')}</div>
          </div>
          <div>
            <div className="font-bold text-ink">{t('skillDetail.latestVersionCreated')}</div>
            <div>{formatDate(classSummary.latestCreatedAt)}</div>
          </div>
          <div>
            <div className="font-bold text-ink">{t('skillDetail.representativeVersion')}</div>
            <div className="break-all">{skillClass.skill_id}</div>
          </div>
          <div>
            <div className="font-bold text-ink">{t('skillDetail.representativeUpdate')}</div>
            <div>{formatDate(skillClass.last_updated)}</div>
          </div>
        </div>
      </section>

      <section className="metrics-row">
        <MetricCard label={t('skillDetail.versions')} value={classSummary.versionCount} hint={t('skillDetail.maxGeneration', { count: classSummary.maxGeneration })} />
        <MetricCard label={t('skillDetail.activeVersions')} value={classSummary.activeCount} hint={t('skillDetail.originsCount', { count: classSummary.origins.length })} />
        <MetricCard label={t('skillDetail.averageScore')} value={classSummary.averageScore.toFixed(1)} hint={t('skillDetail.acrossAllVersions')} />
        <MetricCard label={t('skillDetail.selections')} value={classSummary.totalSelections} hint={t('skillDetail.representativeScore', { score: skillClass.score.toFixed(1) })} />
      </section>

      <section className="panel-surface overflow-hidden relative">
        <div className="px-5 py-4 border-b border-[color:var(--color-border)] bg-surface flex items-center justify-between gap-4 flex-wrap">
          <div>
            <div className="text-xs uppercase tracking-[0.16em] text-muted">{t('skillDetail.evolutionGraph')}</div>
            <h2 className="text-2xl font-bold font-serif mt-1">{t('skillDetail.versionLineage')}</h2>
          </div>
          <SkillVersionFilterBar
            originFilter={originFilter}
            onOriginFilterChange={setOriginFilter}
            tagFilter={tagFilter}
            onTagFilterChange={setTagFilter}
            allOrigins={allOrigins}
            allTags={allTags}
          />
        </div>
        <SkillEvolutionGraph
          graphData={graphData}
          selectedNodeId={selectedVersionId}
          onNodeClick={(node) => openVersion(node.id)}
          onBackgroundClick={closeDrawer}
        />
        {drawerLoading ? (
          <div className="absolute bottom-4 left-4 text-xs text-muted">{t('skillDetail.loadingDrawer')}</div>
        ) : null}
        {drawerError ? (
          <div role="alert" className="skills-message text-danger">{drawerError}{!drawerNotFound && <button type="button" className="btn-outline" onClick={() => setDrawerRetry(value => value + 1)}>{t('common.retry')}</button>}<button type="button" className="btn-outline" onClick={closeDrawer}>{t('common.close')}</button></div>
        ) : null}
      </section>

      {lineageGraph && lineageGraph.nodes.length === 0 ? (
        <EmptyState title={t('skillDetail.noLineageGraph')} description={t('skillDetail.noLineageGraphDesc')} />
      ) : null}

      <div className="version-workspace">
        <section className="panel-surface min-w-0"><div className="panel-heading"><div><h2>{t('drawer.contentDiff')}</h2></div><button type="button" className="btn-outline" onClick={() => openVersion(skillClass.skill_id)}>{t('drawer.openVersion')}</button></div><div className="p-4">
          {(selectedVersion ?? skillClass).lineage.content_diff ? ((selectedVersion ?? skillClass).lineage.content_diff!.length > 250000 ? <EmptyState title={t('drawer.diffTooLarge')} description={t('drawer.diffTooLargeDesc')} /> : <DiffViewer files={parseDiff((selectedVersion ?? skillClass).lineage.content_diff!)} />) : <EmptyState title={t('drawer.noContentDiff')} description={t('drawer.noContentDiffDesc')} />}
        </div></section>
        <aside className="panel-surface version-sidebar"><div className="panel-heading"><h2>{t('skillDetail.versions')}</h2></div><div className="version-list">{(lineageGraph?.nodes ?? []).map(node => <button key={node.skill_id} type="button" aria-pressed={selectedVersionId === node.skill_id} onClick={() => openVersion(node.skill_id)}><span className="font-mono break-all block">{node.name}</span><span className="block text-muted mt-1">{t('drawer.gen', { generation: node.generation })} · {node.score.toFixed(1)} · {t(node.is_active ? 'common.active' : 'common.inactive')}</span></button>)}</div></aside>
      </div>
      <SkillVersionDrawer skill={drawerVersion} isOpen={Boolean(selectedVersion)} onClose={closeDrawer} />
    </div>
  );
}
