import { useEffect, useMemo, useRef } from 'react';
import { Link, useLocation } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import type { SkillDetail } from '../../api';
import { parseDiff } from '../../utils/diffParser';
import SkillTrustBadge from '../SkillTrustBadge';
import EmptyState from '../EmptyState';
import ProgressBar from '../ProgressBar';
import DiffViewer from './DiffViewer';
import { formatDate, formatPercent, truncate } from '../../utils/format';

interface SkillVersionDrawerProps {
  skill: SkillDetail | null;
  isOpen: boolean;
  onClose: () => void;
}

const MAX_RENDERABLE_DIFF_LENGTH = 250_000;
const SKILL_MD_FILENAME = 'SKILL.md';

function resolveSourcePreview(skill: SkillDetail) {
  const snapshot = skill.lineage.content_snapshot;
  if (snapshot && Object.prototype.hasOwnProperty.call(snapshot, SKILL_MD_FILENAME)) {
    return {
      path: SKILL_MD_FILENAME,
      content: snapshot[SKILL_MD_FILENAME] ?? '',
    };
  }

  if (skill.source?.exists && skill.source.content !== null) {
    return {
      path: skill.source.path || skill.path || SKILL_MD_FILENAME,
      content: skill.source.content,
    };
  }

  return null;
}

export default function SkillVersionDrawer({ skill, isOpen, onClose }: SkillVersionDrawerProps) {
  const { t } = useTranslation();
  const location = useLocation();
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (isOpen && skill) heading.current?.focus();
  }, [isOpen, skill?.skill_id]);

  const rawDiff = skill?.lineage.content_diff ?? '';
  const isOversizedDiff = rawDiff.length > MAX_RENDERABLE_DIFF_LENGTH;
  const diffFiles = useMemo(() => (isOversizedDiff ? [] : parseDiff(rawDiff)), [isOversizedDiff, rawDiff]);
  const canShowDiff = rawDiff.trim().length > 0;

  if (!skill || !isOpen) return null;

  const sourcePreview = resolveSourcePreview(skill);

  return (
      <section role="region" aria-labelledby="skill-version-drawer-title" className="version-inspector panel-surface" onKeyDown={event => { if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); onClose(); } }}>
        <div className="drawer-scroll flex h-full w-full flex-col overflow-hidden overscroll-contain">
          <header className="p-4 border-b-2 border-[color:var(--color-border)] flex items-start justify-between gap-3 shrink-0">
            <div className="min-w-0">
              <p className="text-xs uppercase tracking-wide text-muted">{t('drawer.skillVersion')}</p>
              <h2 ref={heading} tabIndex={-1} id="skill-version-drawer-title" className="font-semibold text-lg break-all">{skill.name}</h2>
              <p className="text-xs text-muted font-mono break-all">{skill.skill_id}</p>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Link to={`/skills/${encodeURIComponent(skill.skill_id)}`} state={location.state} className="btn-outline-ink text-sm whitespace-nowrap">
                {t('drawer.openAsMainShort')}
              </Link>
              <button type="button" onClick={onClose} className="btn-outline-ink text-sm whitespace-nowrap">
                {t('common.close')}
              </button>
            </div>
          </header>

          <div className="drawer-scroll drawer-scroll-region flex-1 overflow-y-auto overscroll-contain space-y-4 bg-bg-page p-3 sm:p-4">
            <section className="rounded-[var(--radius)] border-2 border-[color:var(--color-border-dark)] bg-surface p-3 sm:p-4 space-y-3">
              <div className="version-summary flex flex-col sm:flex-row items-start justify-between gap-3">
                <div className="space-y-2 min-w-0 w-full sm:flex-1">
                  <div className="text-xs uppercase tracking-[0.16em] text-muted">{t('drawer.versionSummary')}</div>
                  <SkillTrustBadge skill={skill} showCounts />
                  <div className="version-description text-sm text-muted">{skill.description || t('drawer.noDescriptionAvailable')}</div>
                  <div className="flex flex-wrap gap-2 text-xs">
                    {skill.category?.trim() && <span className="tag px-2 py-1">{skill.category}</span>}
                    {skill.origin?.trim() && <span className="tag px-2 py-1">{skill.origin}</span>}
                    <span className="tag px-2 py-1">{t('drawer.gen', { generation: skill.generation })}</span>
                    <span className="tag px-2 py-1">{skill.is_active ? t('common.active') : t('common.inactive')}</span>
                    {skill.tags.map((tag) => (
                      <span key={tag} className="tag px-2 py-1">{tag}</span>
                    ))}
                  </div>
                </div>
                <div className="text-right shrink-0">
                  <div className="text-4xl font-semibold font-mono leading-none">{skill.score.toFixed(1)}</div>
                  <div className="text-xs uppercase tracking-[0.16em] text-muted mt-2">{t('drawer.versionScore')}</div>
                </div>
              </div>
            </section>

            <section className="rounded-[var(--radius)] border-2 border-[color:var(--color-border-dark)] bg-surface p-4 space-y-4">
              <div>
                <div className="text-xs uppercase tracking-[0.16em] text-muted">{t('drawer.metrics')}</div>
                <h3 className="text-xl font-bold font-serif mt-1">{t('drawer.executionQuality')}</h3>
              </div>
              <div className="space-y-4">
                <ProgressBar label={t('drawer.effectiveRate')} value={skill.effective_rate} colorClass="bg-primary" />
                <ProgressBar label={t('drawer.completionRate')} value={skill.completion_rate} colorClass="bg-accent" />
                <ProgressBar label={t('drawer.appliedRate')} value={skill.applied_rate} colorClass="bg-teal" />
                <ProgressBar label={t('drawer.fallbackRate')} value={skill.fallback_rate} colorClass="bg-danger" />
              </div>
              <div className="grid grid-cols-2 gap-3 text-sm text-muted">
                <div><div className="font-bold text-ink">{t('drawer.selectionsLabel')}</div><div>{skill.total_selections}</div></div>
                <div><div className="font-bold text-ink">{t('drawer.appliedLabel')}</div><div>{skill.total_applied}</div></div>
                <div><div className="font-bold text-ink">{t('drawer.completionsLabel')}</div><div>{skill.total_completions}</div></div>
                <div><div className="font-bold text-ink">{t('drawer.fallbacksLabel')}</div><div>{skill.total_fallbacks}</div></div>
              </div>
            </section>

            <section className="rounded-[var(--radius)] border-2 border-[color:var(--color-border-dark)] bg-surface p-4 text-sm space-y-2">
              <h3 className="font-bold">{t('drawer.versionMetadata')}</h3>
              <p><strong>{t('drawer.origin')}</strong> {skill.origin}</p>
              <p><strong>{t('drawer.generation')}</strong> {skill.generation}</p>
              <p><strong>{t('drawer.visibility')}</strong> {skill.visibility}</p>
              <p><strong>{t('drawer.created')}</strong> {formatDate(skill.lineage.created_at)}</p>
              <p><strong>{t('drawer.firstSeen')}</strong> {formatDate(skill.first_seen)}</p>
              <p><strong>{t('drawer.lastUpdated')}</strong> {formatDate(skill.last_updated)}</p>
              <p><strong>{t('drawer.skillPath')}</strong> <span className="break-all">{skill.path || t('common.unavailable')}</span></p>
              <p><strong>{t('drawer.skillDir')}</strong> <span className="break-all">{skill.skill_dir || t('common.unavailable')}</span></p>
              <p><strong>{t('drawer.parentIds')}</strong> {skill.parent_skill_ids.length ? skill.parent_skill_ids.join(', ') : t('common.none')}</p>
              <p><strong>{t('drawer.evolutionAction')}</strong> <span className="break-all">{skill.latest_evolution_action_id || t('common.none')}</span></p>
              <p><strong>{t('drawer.provenanceRefs')}</strong> <span className="break-all">{skill.evolution_provenance_refs?.length ? skill.evolution_provenance_refs.join(', ') : t('common.none')}</span></p>
              <p><strong>{t('drawer.changeSummary')}</strong> {skill.lineage.change_summary || t('common.none')}</p>
              <p><strong>{t('drawer.effectiveScore')}</strong> {formatPercent(skill.effective_rate)}</p>
            </section>

            <section className="rounded-[var(--radius)] border-2 border-[color:var(--color-border-dark)] bg-surface p-4 space-y-4">
              <div>
                <div className="text-xs uppercase tracking-[0.16em] text-muted">{t('drawer.diff')}</div>
                <h3 className="text-xl font-bold font-serif mt-1">{t('drawer.contentDiff')}</h3>
              </div>
              {isOversizedDiff ? (
                <EmptyState title={t('drawer.diffTooLarge')} description={t('drawer.diffTooLargeDesc')} />
              ) : canShowDiff ? (
                diffFiles.length > 0 ? (
                  <DiffViewer files={diffFiles} />
                ) : (
                  <EmptyState title={t('drawer.diffUnavailable')} description={t('drawer.diffUnavailableDesc')} />
                )
              ) : (
                <EmptyState title={t('drawer.noContentDiff')} description={t('drawer.noContentDiffDesc')} />
              )}
            </section>

            <section className="rounded-[var(--radius)] border-2 border-[color:var(--color-border-dark)] bg-surface p-4 space-y-4">
              <div>
                <div className="text-xs uppercase tracking-[0.16em] text-muted">{t('drawer.source')}</div>
                <h3 className="text-xl font-bold font-serif mt-1">{t('drawer.skillMdPreview')}</h3>
              </div>
              {sourcePreview ? (
                <div className="space-y-3">
                  <div className="text-xs text-muted break-all">{sourcePreview.path}</div>
                  <pre className="field-surface p-4 text-xs overflow-auto max-h-[320px] whitespace-pre-wrap">{sourcePreview.content}</pre>
                </div>
              ) : (
                <EmptyState title={t('drawer.sourceUnavailable')} description={t('drawer.sourceUnavailableDesc')} />
              )}
            </section>

            <section className="rounded-[var(--radius)] border-2 border-[color:var(--color-border-dark)] bg-surface p-4 space-y-4">
              <div>
                <div className="text-xs uppercase tracking-[0.16em] text-muted">{t('drawer.analyses')}</div>
                <h3 className="text-xl font-bold font-serif mt-1">{t('drawer.recentAnalyses')}</h3>
              </div>
              {skill.recent_analyses.length > 0 ? (
                <div className="space-y-3">
                  {skill.recent_analyses.map((analysis) => (
                    <div key={`${analysis.task_id}-${analysis.timestamp}`} className="panel-subtle p-4 bg-surface space-y-2">
                      <div className="flex items-center justify-between gap-3">
                        <div className="font-bold truncate">{analysis.task_id}</div>
                        <div className="text-xs text-muted">{formatDate(analysis.timestamp)}</div>
                      </div>
                      <div className="text-sm text-muted">{truncate(analysis.execution_note || t('drawer.noExecutionNote'), 220)}</div>
                      <div className="text-xs text-muted">
                        {t('drawer.analysisCompleted', {
                          value: analysis.task_completed ? t('common.yes') : t('common.no'),
                          toolIssues: analysis.tool_issues.length,
                          suggestions: analysis.evolution_suggestions.length,
                        })}
                      </div>
                    </div>
                  ))}
                </div>
              ) : (
                <EmptyState title={t('drawer.noAnalysesYet')} description={t('drawer.noAnalysesDesc')} />
              )}
            </section>
          </div>
        </div>
      </section>
  );
}
