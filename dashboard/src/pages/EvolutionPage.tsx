import { useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useLocation, useNavigate } from 'react-router-dom';
import './EvolutionPage.css';
import { isAxiosError } from 'axios';
import {
  evolutionApi,
  type EvidenceRefPreview,
  type EvolutionAction,
  type EvolutionCandidate,
  type EvolutionJob,
  type EvolutionReviewItem,
  type QualitySignalAuditRow,
} from '../api';
import CuratorSettings from '../components/CuratorSettings';
import EmptyState from '../components/EmptyState';
import { formatDate, truncate } from '../utils/format';

type JsonRecord = Record<string, unknown>;

const CLOSED = ['completed', 'rejected', 'closed', 'promoted', 'superseded', 'committed', 'committed_reconciled'];

function statusTone(status: string) {
  if (['completed', 'committed', 'committed_reconciled', 'promoted'].includes(status)) {
    return 'text-accent';
  }
  if (['failed', 'failed_needs_review', 'rejected'].includes(status)) {
    return 'text-danger';
  }
  if (['failed_retryable', 'running', 'committing'].includes(status)) {
    return 'text-primary';
  }
  return 'text-muted';
}

function JsonPreview({ value }: { value: unknown }) {
  const { t } = useTranslation();
  return (
    <details><summary>{t('evolution.technicalDetails')}</summary>
    <pre className="field-surface max-h-[320px] overflow-auto p-3 text-xs whitespace-pre-wrap">
      {JSON.stringify(value, null, 2)}
    </pre></details>
  );
}

const INTERVAL_PRESETS = [5, 15, 30, 60, 120, 360, 720, 1440];

function EvolutionIntervalControl({ onSummary }: { onSummary: (value: string) => void }) {
  const { t } = useTranslation();
  const [minutes, setMinutes] = useState<number | null>(null);
  const [savedMinutes, setSavedMinutes] = useState<number | null>(null);
  const [busy, setBusy] = useState(true);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const updateInterval = async (save: boolean) => {
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      const result = save && minutes !== null
        ? await evolutionApi.setInterval(minutes)
        : await evolutionApi.getInterval();
      setMinutes(result.minutes);
      setSavedMinutes(result.minutes);
      setSaved(save);
      onSummary(t('evolution.intervalMinutes', { count: result.minutes }));
    } catch (err) {
      const data = isAxiosError(err) ? err.response?.data : null;
      const message = typeof data?.error === 'string' ? data.error : data?.message;
      onSummary(t('evolution.intervalLoadError'));
      setError(typeof message === 'string' && message.trim()
        ? message
        : t(save ? 'evolution.intervalSaveError' : 'evolution.intervalLoadError'));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => { void updateInterval(false); }, []);

  const options = [...new Set([...INTERVAL_PRESETS, ...(savedMinutes === null ? [] : [savedMinutes])])]
    .sort((a, b) => a - b);

  return (
    <section className="panel-surface p-4 flex flex-wrap items-center gap-x-6 gap-y-3" aria-labelledby="evolution-interval-label" aria-busy={busy}>
      <div className="min-w-0 flex-1 basis-64">
        <label id="evolution-interval-label" htmlFor="evolution-interval" className="text-sm font-semibold">
          {t('evolution.intervalLabel')}
        </label>
        <p id="evolution-interval-hint" className="text-xs text-muted mt-1">{t('evolution.intervalHint')}</p>
      </div>
      <div className="grid w-full grid-cols-[minmax(0,1fr)_auto] items-center gap-3 sm:w-auto">
        <select
          id="evolution-interval"
          className="field-surface min-h-10 px-3 py-2 text-sm disabled:opacity-50"
          aria-describedby="evolution-interval-hint evolution-interval-status"
          disabled={busy || minutes === null}
          value={minutes ?? ''}
          onChange={event => { setMinutes(Number(event.target.value)); setSaved(false); setError(null); }}
        >
          {minutes === null ? <option value="">{busy ? t('common.loading') : t('evolution.intervalUnavailable')}</option> : null}
          {options.map(value => (
            <option key={value} value={value}>
              {value % 60 === 0
                ? t('evolution.intervalHours', { count: value / 60 })
                : t('evolution.intervalMinutes', { count: value })}
            </option>
          ))}
        </select>
        <button
          type="button"
          className="btn-outline-ink text-sm disabled:opacity-50"
          disabled={busy || (minutes !== null && minutes === savedMinutes)}
          onClick={() => void updateInterval(minutes !== null)}
        >
          {busy ? t(minutes === null ? 'common.loading' : 'evolution.intervalSaving')
            : t(minutes === null ? 'common.retry' : 'evolution.intervalSave')}
        </button>
      </div>
      <div id="evolution-interval-status" className={`w-full text-xs ${error ? 'text-danger' : 'text-accent'}`} role={error ? 'alert' : 'status'}>
        {error || (saved ? t('evolution.intervalSaved') : '')}
      </div>
    </section>
  );
}

export default function EvolutionPage() {
  const { t } = useTranslation();
  const confirmation = useRef<HTMLDialogElement>(null);
  const [rejectTarget, setRejectTarget] = useState<EvolutionCandidate | null>(null);
  const [jobs, setJobs] = useState<EvolutionJob[]>([]);
  const [candidates, setCandidates] = useState<EvolutionCandidate[]>([]);
  const [reviewItems, setReviewItems] = useState<EvolutionReviewItem[]>([]);
  const [qualitySignals, setQualitySignals] = useState<QualitySignalAuditRow[]>([]);
  const jobStatus = 'all';
  const candidateStatus = 'all';
  const navigate = useNavigate();
  const location = useLocation();
  const mobileDetail = Boolean(location.state?.evolutionDetail);
  const origin = useRef<{ button: HTMLElement | null; scroll: number }>({ button: null, scroll: 0 });
  const wasDetail = useRef(false);
  const enteredDetail = useRef(false);
  const [historyLimit, setHistoryLimit] = useState(10);
  const [groupLimit, setGroupLimit] = useState(10);
  const [intervalSummary, setIntervalSummary] = useState('');
  const [curatorSummary, setCuratorSummary] = useState('');
  const label = (code: string | null | undefined) => code ? t(`evolution.codes.${code}`, { defaultValue: t('evolution.unknownReason') }) : t('common.none');
  const enterDetail = () => {
    if (window.innerWidth >= 1000 || mobileDetail) return;
    enteredDetail.current = true;
    origin.current = { button: document.activeElement as HTMLElement, scroll: window.scrollY };
    navigate(location.pathname + location.search, { state: { ...location.state, evolutionDetail: true } });
  };
  useEffect(() => {
    if (mobileDetail && window.innerWidth < 1000) {
      document.getElementById('evolution-inspector-title')?.focus();
      window.scrollTo(0, 0);
    } else if (wasDetail.current) {
      if (origin.current.button?.isConnected) {
        origin.current.button.focus({ preventScroll: true });
        window.scrollTo(0, origin.current.scroll);
      } else {
        const heading = document.getElementById('evolution-signals-title');
        heading?.scrollIntoView({ block: 'start' });
        heading?.focus({ preventScroll: true });
      }
    }
    wasDetail.current = mobileDetail;
  }, [mobileDetail]);
  const [selectedCandidate, setSelectedCandidate] = useState<EvolutionCandidate | null>(null);
  const [selectedReviewItem, setSelectedReviewItem] = useState<EvolutionReviewItem | null>(null);
  const [selectedJob, setSelectedJob] = useState<EvolutionJob | null>(null);
  const [selectedQualitySignal, setSelectedQualitySignal] = useState<QualitySignalAuditRow | null>(null);
  const closeMobileDetail = () => {
    if (enteredDetail.current && window.history.state?.idx > 0) {
      enteredDetail.current = false;
      navigate(-1);
    } else {
      const { evolutionDetail: _detail, ...state } = location.state ?? {};
      navigate(location.pathname + location.search, { replace: true, state });
      setSelectedQualitySignal(null); setSelectedCandidate(null); setSelectedReviewItem(null); setSelectedJob(null);
    }
  };
  useEffect(() => {
    if (!mobileDetail) return;
    const onKey = (event: KeyboardEvent) => { if (event.key === 'Escape' && window.innerWidth < 1000) { event.preventDefault(); closeMobileDetail(); } };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [mobileDetail, location.key]);
  const [selectedDecision, setSelectedDecision] = useState<JsonRecord | null>(null);
  const [selectedAction, setSelectedAction] = useState<EvolutionAction | null>(null);
  const [selectedRef, setSelectedRef] = useState<EvidenceRefPreview | null>(null);
  const [loading, setLoading] = useState(true);
  const [detailLoading, setDetailLoading] = useState(false);
  const [busyCandidateId, setBusyCandidateId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [qualitySignalError, setQualitySignalError] = useState<string | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);

  const reload = async () => {
    setLoading(true);
    setError(null);
    setQualitySignalError(null);
    try {
      const [nextJobs, nextCandidates, nextReviewItems] = await Promise.all([
        evolutionApi.listJobs({ status: jobStatus, limit: 100 }),
        evolutionApi.listCandidates({ status: candidateStatus, limit: 100 }),
        evolutionApi.listReviewItems({ limit: 100 }),
      ]);
      setJobs(nextJobs);
      setCandidates(nextCandidates);
      setReviewItems(nextReviewItems);
    } catch (err) {
      setError(err instanceof Error ? err.message : t('evolution.failedToLoad'));
    } finally {
      setLoading(false);
    }
    try {
      setQualitySignals(await evolutionApi.listQualitySignals({ limit: 100 }));
    } catch (err) {
      setQualitySignalError(err instanceof Error ? err.message : t('evolution.failedToLoadSignals'));
    }
  };

  useEffect(() => {
    void reload();
  }, [candidateStatus, jobStatus]);

  const summary = useMemo(() => {
    const openJobs = jobs.filter((job) => ['pending', 'running', 'failed_retryable'].includes(job.status)).length;
    const failedJobs = jobs.filter((job) => job.status.startsWith('failed')).length;
    const pendingCandidates = candidates.filter((candidate) => candidate.status === 'pending').length;
    const pendingReviews = reviewItems.length;
    return { openJobs, failedJobs, pendingCandidates, pendingReviews };
  }, [candidates, jobs, reviewItems]);

  const loadCandidate = async (candidate: EvolutionCandidate) => {
    enterDetail();
    setDetailLoading(true);
    setDetailError(null);
    setSelectedReviewItem(null);
    setSelectedJob(null);
    setSelectedQualitySignal(null);
    setSelectedRef(null);
    setSelectedAction(null);
    try {
      const [detail, decision] = await Promise.all([
        evolutionApi.getCandidate(candidate.candidate_id),
        evolutionApi.getDecision(candidate.decision_id),
      ]);
      setSelectedCandidate(detail);
      setRejectTarget(detail);
      setSelectedDecision(decision);
    } catch (err) {
      setDetailError(err instanceof Error ? err.message : t('evolution.failedToLoadDetails'));
    } finally {
      setDetailLoading(false);
    }
  };

  const loadAction = async (actionId: string) => {
    setDetailLoading(true);
    setDetailError(null);
    setSelectedReviewItem(null);
    setSelectedJob(null);
    setSelectedQualitySignal(null);
    setSelectedCandidate(null);
    setSelectedDecision(null);
    setSelectedRef(null);
    try {
      setSelectedAction(await evolutionApi.getAction(actionId));
    } catch (err) {
      setDetailError(err instanceof Error ? err.message : t('evolution.failedToLoadDetails'));
    } finally {
      setDetailLoading(false);
    }
  };

  const loadRefPreview = async (refId: string) => {
    setDetailLoading(true);
    setDetailError(null);
    try {
      setSelectedRef(await evolutionApi.previewEvidenceRef(refId, 2000));
    } catch (err) {
      setDetailError(err instanceof Error ? err.message : t('evolution.failedToLoadRef'));
    } finally {
      setDetailLoading(false);
    }
  };

  const loadJob = async (job: EvolutionJob) => {
    enterDetail();
    setDetailLoading(true);
    setDetailError(null);
    setSelectedCandidate(null);
    setSelectedReviewItem(null);
    setSelectedQualitySignal(null);
    setSelectedAction(null);
    setSelectedRef(null);
    try {
      const detail = await evolutionApi.getJob(job.job_id);
      setSelectedJob(detail);
      setSelectedDecision(detail.decision_ids[0] ? await evolutionApi.getDecision(detail.decision_ids[0]) : null);
    } catch (err) {
      setDetailError(err instanceof Error ? err.message : t('evolution.failedToLoadDetails'));
    } finally {
      setDetailLoading(false);
    }
  };

  const loadReviewItem = async (item: EvolutionReviewItem) => {
    if (item.item_type === 'candidate' && item.candidate_id) {
      const candidate = candidates.find((candidateItem) => candidateItem.candidate_id === item.candidate_id);
      if (candidate) {
        await loadCandidate(candidate);
        setSelectedReviewItem(item);
        return;
      }
    }
    setDetailLoading(true);
    setDetailError(null);
    setSelectedCandidate(null);
    setSelectedJob(null);
    setSelectedQualitySignal(null);
    setSelectedAction(null);
    setSelectedRef(null);
    setSelectedReviewItem(item);
    enterDetail();
    try {
      setSelectedDecision(item.decision_id ? await evolutionApi.getDecision(item.decision_id) : null);
    } catch (err) {
      setDetailError(err instanceof Error ? err.message : t('evolution.failedToLoadDetails'));
    } finally {
      setDetailLoading(false);
    }
  };

  const selectQualitySignal = (signal: QualitySignalAuditRow) => {
    enterDetail();
    setDetailLoading(false);
    setDetailError(null);
    setSelectedCandidate(null);
    setSelectedReviewItem(null);
    setSelectedJob(null);
    setSelectedDecision(null);
    setSelectedAction(null);
    setSelectedRef(null);
    setSelectedQualitySignal(signal);
  };

  const rejectCandidate = async (candidate: EvolutionCandidate) => {
    setBusyCandidateId(candidate.candidate_id);
    setDetailError(null);
    try {
      const updated = await evolutionApi.rejectCandidate(candidate.candidate_id, 'manual reject from dashboard');
      setSelectedCandidate(updated);
      setSelectedReviewItem(null);
      await reload();
    } catch (err) {
      setDetailError(err instanceof Error ? err.message : t('evolution.failedToUpdateCandidate'));
    } finally {
      setBusyCandidateId(null);
    }
  };

  const signalGroups = useMemo(() => {
    const groups = new Map<string, { key: string; signal: QualitySignalAuditRow; rows: QualitySignalAuditRow[] }>();
    qualitySignals.forEach(signal => {
      const key = JSON.stringify([signal.skill_id || signal.subject_id, signal.signal_type, signal.actionability, signal.not_triggerable_reason]);
      const group = groups.get(key);
      if (group) group.rows.push(signal); else groups.set(key, { key, signal, rows: [signal] });
    });
    const priority = (signal: QualitySignalAuditRow) => signal.actionability === 'trigger_review' && !signal.not_triggerable_reason ? 0 : signal.actionability === 'manual_review' ? 1 : 2;
    return [...groups.values()].sort((a, b) => priority(a.signal) - priority(b.signal));
  }, [qualitySignals]);
  const history = [
    ...jobs.filter(row => CLOSED.includes(row.status)).map(row => ({ id: row.job_id, status: row.status, title: label(row.reason), date: row.updated_at || row.created_at, open: () => void loadJob(row) })),
    ...candidates.filter(row => CLOSED.includes(row.status)).map(row => ({ id: row.candidate_id, status: row.status, title: label(row.proposed_action), date: row.updated_at, open: () => void loadCandidate(row) })),
    ...reviewItems.filter(row => CLOSED.includes(row.status)).map(row => ({ id: row.item_id, status: row.status, title: label(row.item_type), date: row.updated_at, open: () => void loadReviewItem(row) })),
  ].sort((a, b) => b.date.localeCompare(a.date));

  return (
    <div className={`page evolution-page ${mobileDetail ? 'mobile-detail-active' : ''}`}>
      <div className="page-heading">
        <div>
          <h1>{t('evolution.title')}</h1>
        </div>
        <button type="button" className="btn-outline-ink text-sm" onClick={() => void reload()}>
          {t('evolution.refresh')}
        </button>
      </div>

      <section className="evolution-summary" aria-labelledby="needs-decision">
        <h2 id="needs-decision">{t('evolution.needsDecision')}</h2>
        <p>{loading && !jobs.length && !candidates.length ? t('common.loading') : t('evolution.decisionSummary', { candidates: summary.pendingCandidates, jobs: summary.openJobs })}</p>
        <p className="text-xs text-muted">{t('evolution.sampleScope')}{[jobs, candidates, reviewItems, qualitySignals].some(rows => rows.length >= 100) ? ` · ${t('evolution.sampleTruncated')}` : ''}</p>
      </section>
      <section className={`evolution-layout ${mobileDetail ? 'is-detail' : ''}`}>
        <div className="evolution-list space-y-6" aria-busy={loading}>
          {loading ? <p role="status">{t('common.loading')}</p> : null}
          {error ? <p role="alert" className="text-danger">{error}</p> : null}
          <section className="panel-surface p-5 space-y-4">
            <h2>{t('evolution.reviewQueue')}</h2>
            {reviewItems.filter(item => !CLOSED.includes(item.status)).map(item => <article className="evolution-row" key={item.item_id}>
              <div><h3>{label(item.item_type)}</h3><p>{label(item.status)}</p><p className="text-xs text-muted">{formatDate(item.updated_at || item.created_at)}</p></div>
              <button className="btn-outline-ink" onClick={() => void loadReviewItem(item)}>{t('evolution.inspectReview')}</button>
            </article>)}
            {candidates.filter(candidate => candidate.status === 'pending').map(candidate => <article className="evolution-row" key={candidate.candidate_id}>
              <div><h3>{label(candidate.proposed_action)}</h3><p className="font-mono break-words">{candidate.target_skill_ids.join(', ')}</p><p>{label(candidate.status)}</p></div>
              <div className="flex flex-wrap gap-2"><button className="btn-outline-ink" onClick={() => void loadCandidate(candidate)}>{t('evolution.inspectReview')}</button><button className="btn-outline-ink" disabled={Boolean(busyCandidateId)} onClick={() => { setRejectTarget(candidate); confirmation.current?.showModal(); }}>{t('evolution.reject')}</button></div>
            </article>)}
            {!loading && !error && !summary.pendingCandidates && !reviewItems.some(item => !CLOSED.includes(item.status)) ? <EmptyState title={t('evolution.noReviewItems')} description={t('evolution.noReviewItemsDesc')} /> : null}
          </section>
          <section className="panel-surface p-5 space-y-4">
            <h2>{t('evolution.triggerJobs')}</h2>
            {jobs.filter(job => !CLOSED.includes(job.status)).sort((a, b) => Number(a.status === 'failed') - Number(b.status === 'failed')).map(job => <article className="evolution-row" key={job.job_id}>
              <div><h3>{label(job.reason)}</h3><p className={statusTone(job.status)}>{label(job.status)}</p>{job.status === 'failed' || job.status === 'failed_needs_review' ? <p className="text-danger">{t('evolution.manualReview')}</p> : null}<p className="text-xs text-muted">{label(job.trigger_type)} · {formatDate(job.created_at)}</p></div>
              <button className="btn-outline-ink" onClick={() => void loadJob(job)}>{t('evolution.inspectJob')}</button>
            </article>)}
            {!loading && !error && !jobs.some(job => !CLOSED.includes(job.status)) ? <p className="text-muted">{t('evolution.noJobs')}</p> : null}
          </section>
          <section className="panel-surface p-5 space-y-4">
            <h2 id="evolution-signals-title" tabIndex={-1}>{t('evolution.signalGroups')}</h2>
            {qualitySignalError ? <p role="alert" className="text-danger">{qualitySignalError}</p> : null}
            {signalGroups.slice(0, groupLimit).map(group => <article className="evolution-signal-group" key={group.key}>
              <h3 className="font-mono break-words">{group.signal.skill_id || group.signal.subject_id || t('evolution.noSkill')}</h3>
              <p>{label(group.signal.signal_type)}</p>
              <p className="text-sm">{group.signal.not_triggerable_reason || group.signal.actionability !== 'trigger_review' ? t('evolution.observationOnly') : t('evolution.triggerable')}</p>
              <p className="text-xs text-muted">{label(group.signal.evidence_status === 'missing_skill_context' ? group.signal.evidence_status : group.signal.not_triggerable_reason || group.signal.actionability)} · {t('evolution.instances', { count: group.rows.length })}</p>
              <p className="text-xs text-muted">{t('evolution.signalTimeUnavailable')}</p>
              <button className="btn-outline-ink" onClick={() => selectQualitySignal(group.signal)}>{t('evolution.open')}</button>
              <details><summary>{t('evolution.instances', { count: group.rows.length })}</summary><div className="space-y-2">{group.rows.map((signal, index) => <div className="evolution-row" key={`${signal.signal_ref}-${index}`}><span className="font-mono text-xs break-all">{signal.signal_ref || t('common.none')}</span><button className="btn-outline-ink" onClick={() => selectQualitySignal(signal)}>{t('evolution.open')}</button></div>)}</div></details>
            </article>)}
            {groupLimit < signalGroups.length ? <button className="btn-outline-ink" onClick={() => setGroupLimit(value => value + 10)}>{t('evolution.showMore')}</button> : null}
            {!loading && !qualitySignalError && qualitySignals.length === 0 ? <p className="text-muted">{t('evolution.noQualitySignals')}</p> : null}
          </section>
          <details className="panel-surface p-5 evolution-history"><summary>{t('evolution.history')} · {history.length} — {t('evolution.sampleScope')}</summary>
            {history.slice(0, historyLimit).map(row => <div className="evolution-row" key={row.id}><div><p>{row.title}</p><p className="text-xs text-muted">{label(row.status)} · {formatDate(row.date)}</p></div><button className="btn-outline-ink" onClick={row.open}>{t('evolution.open')}</button></div>)}
            {historyLimit < history.length ? <button className="btn-outline-ink" onClick={() => setHistoryLimit(value => value + 10)}>{t('evolution.showMore')}</button> : null}
          </details>
        </div>

        <aside id="evolution-inspector" tabIndex={-1} aria-label={t('evolution.auditDetail')} className="panel-surface p-5 space-y-5 evolution-inspector">
          <div>
            <button type="button" className="btn-outline-ink evolution-back" onClick={closeMobileDetail}>{t('evolution.backToSignals')}</button>
            <h2 id="evolution-inspector-title" tabIndex={-1} className="font-semibold mt-1">{selectedQualitySignal ? label(selectedQualitySignal.signal_type) : selectedJob ? label(selectedJob.reason) : selectedCandidate ? label(selectedCandidate.proposed_action) : selectedReviewItem ? label(selectedReviewItem.item_type) : t('evolution.auditDetail')}</h2>
          </div>
          {detailLoading ? <div className="text-sm text-muted">{t('common.loading')}</div> : null}
          {detailError ? <div className="text-sm text-danger">{detailError}</div> : null}
          {!selectedCandidate && !selectedAction && !selectedReviewItem && !selectedJob && !selectedQualitySignal ? (
            <EmptyState title={t('evolution.noSelection')} description={t('evolution.noSelectionDesc')} />
          ) : null}

          {selectedQualitySignal ? (
            <section className="space-y-3 text-sm">
              <div className="flex items-center justify-between gap-3">
                <h3 className="font-bold">{t('evolution.selectedQualitySignal')}</h3>
                <span className={statusTone(selectedQualitySignal.job_status || selectedQualitySignal.admission_status)}>
                  {label(selectedQualitySignal.job_status || selectedQualitySignal.admission_status)}
                </span>
              </div>
              <div className="font-mono text-xs break-all">
                {selectedQualitySignal.signal_ref || selectedQualitySignal.job_id || t('common.none')}
              </div>
              <div className="space-y-2">
                <div><strong>{t('evolution.signalType')}</strong> {label(selectedQualitySignal.signal_type)}</div>
                <div><strong>{t('evolution.subject')}</strong> {label(selectedQualitySignal.subject_type)} / <span className="font-mono break-all">{selectedQualitySignal.subject_id || t('common.none')}</span></div>
                <div><strong>{t('evolution.skillId')}</strong> <span className="font-mono break-all">{selectedQualitySignal.skill_id || t('common.none')}</span></div>
                <div><strong>{t('evolution.actionability')}</strong> {label(selectedQualitySignal.actionability)} / {label(selectedQualitySignal.evidence_status)}</div>
                <div><strong>{t('evolution.notTriggerableReason')}</strong> {selectedQualitySignal.not_triggerable_reason ? label(selectedQualitySignal.not_triggerable_reason) : t('evolution.triggerable')}</div>
                <div><strong>{t('evolution.job')}</strong> <span className="font-mono break-all">{selectedQualitySignal.job_id || t('common.none')}</span> / {label(selectedQualitySignal.job_status)}</div>
                <div><strong>{t('evolution.admission')}</strong> {label(selectedQualitySignal.admission_status)}</div>
                <div><strong>{t('evolution.hardFailures')}</strong> {selectedQualitySignal.admission_hard_failures.length ? selectedQualitySignal.admission_hard_failures.map(label).join(', ') : t('common.none')}</div>
                <div><strong>{t('evolution.warnings')}</strong> {selectedQualitySignal.admission_warnings.length ? selectedQualitySignal.admission_warnings.map(label).join(', ') : t('common.none')}</div>
                <div><strong>{t('evolution.rawBackrefs')}</strong> {selectedQualitySignal.raw_backref_count}</div>
              </div>
              <JsonPreview value={selectedQualitySignal} />
            </section>
          ) : null}

          {selectedJob ? (
            <section className="space-y-3 text-sm">
              <div className="flex items-center justify-between gap-3">
                <h3 className="font-bold">{t('evolution.selectedJob')}</h3>
                <span className={statusTone(selectedJob.status)}>{label(selectedJob.status)}</span>
              </div>
              <div className="font-mono text-xs break-all">{selectedJob.job_id}</div>
              <div className="space-y-2">
                <div><strong>{t('evolution.trigger')}</strong> {label(selectedJob.trigger_type)} · {label(selectedJob.reason)}</div>
                <div><strong>{t('evolution.profile')}</strong> {label(selectedJob.evidence_profile)} · {label(selectedJob.subprofile)}</div>
                <div><strong>{t('evolution.watermark')}</strong> {selectedJob.manifest_watermark ?? t('common.none')}</div>
                <div><strong>{t('evolution.error')}</strong> {selectedJob.error || t('common.none')}</div>
              </div>
              <div className="space-y-2">
                <div className="font-bold">{t('evolution.linkedRecords')}</div>
                <div className="flex flex-wrap gap-2">
                  {selectedJob.packet_ids.map((packetId) => (
                    <button
                      key={packetId}
                      type="button"
                      className="tag max-w-full px-2 py-1 text-xs"
                      onClick={() => {
                        void (async () => {
                          setDetailLoading(true);
                          try {
                            setSelectedDecision(await evolutionApi.getPacket(packetId));
                          } catch (err) {
                            setDetailError(err instanceof Error ? err.message : t('evolution.failedToLoadDetails'));
                          } finally {
                            setDetailLoading(false);
                          }
                        })();
                      }}
                    >
                      {truncate(packetId, 32)}
                    </button>
                  ))}
                  {selectedJob.decision_ids.map((decisionId) => (
                    <button
                      key={decisionId}
                      type="button"
                      className="tag max-w-full px-2 py-1 text-xs"
                      onClick={() => {
                        void (async () => {
                          setDetailLoading(true);
                          try {
                            setSelectedDecision(await evolutionApi.getDecision(decisionId));
                          } catch (err) {
                            setDetailError(err instanceof Error ? err.message : t('evolution.failedToLoadDetails'));
                          } finally {
                            setDetailLoading(false);
                          }
                        })();
                      }}
                    >
                      {truncate(decisionId, 32)}
                    </button>
                  ))}
                  {selectedJob.action_ids.map((actionId) => (
                    <button
                      key={actionId}
                      type="button"
                      className="tag max-w-full px-2 py-1 text-xs"
                      onClick={() => void loadAction(actionId)}
                    >
                      {truncate(actionId, 32)}
                    </button>
                  ))}
                </div>
              </div>
              {selectedDecision ? (
                <div className="space-y-2">
                  <div className="font-bold">{t('evolution.selectedPayload')}</div>
                  <JsonPreview value={selectedDecision} />
                </div>
              ) : null}
              <JsonPreview value={selectedJob} />
            </section>
          ) : null}

          {selectedReviewItem && !selectedCandidate ? (
            <section className="space-y-3 text-sm">
              <div className="flex items-center justify-between gap-3">
                <h3 className="font-bold">{t('evolution.selectedReviewItem')}</h3>
                <span className={statusTone(selectedReviewItem.status)}>{label(selectedReviewItem.status)}</span>
              </div>
              <div className="font-mono text-xs break-all">{selectedReviewItem.item_id}</div>
              <div className="space-y-2">
                <div><strong>{t('evolution.reviewType')}</strong> {label(selectedReviewItem.item_type)}</div>
                <div><strong>{t('evolution.reviewSummary')}</strong> {label(selectedReviewItem.summary)}</div>
                <div><strong>{t('evolution.approvalState')}</strong> {selectedReviewItem.approval_available ? t('evolution.approvalAvailable') : t('evolution.inspectOnly')}</div>
                <div><strong>{t('evolution.reviewNote')}</strong> {label(selectedReviewItem.review_note)}</div>
                <div><strong>{t('evolution.decision')}</strong> <span className="font-mono break-all">{selectedReviewItem.decision_id || t('common.none')}</span></div>
              </div>
              <JsonPreview value={selectedReviewItem} />
              {selectedDecision ? (
                <div className="space-y-2">
                  <div className="font-bold">{t('evolution.decisionPayload')}</div>
                  <JsonPreview value={selectedDecision} />
                </div>
              ) : null}
            </section>
          ) : null}

          {selectedCandidate ? (
            <section className="space-y-3 text-sm">
              <div className="flex items-center justify-between gap-3">
                <h3 className="font-bold">{t('evolution.selectedCandidate')}</h3>
                <span className={statusTone(selectedCandidate.status)}>{label(selectedCandidate.status)}</span>
              </div>
              <div className="font-mono text-xs break-all">{selectedCandidate.candidate_id}</div>
              <JsonPreview value={selectedCandidate} />
              <div className="space-y-2">
                <div><strong>{t('evolution.decision')}</strong> <span className="font-mono break-all">{selectedCandidate.decision_id}</span></div>
                <div><strong>{t('evolution.action')}</strong> {label(selectedCandidate.proposed_action)}</div>
                <div><strong>{t('evolution.targetsLabel')}</strong> {selectedCandidate.target_skill_ids.length ? selectedCandidate.target_skill_ids.join(', ') : t('common.none')}</div>
                <div><strong>{t('evolution.blockedReason')}</strong> {label(selectedCandidate.blocked_reason)}</div>
                <div><strong>{t('evolution.neededEvidence')}</strong> {selectedCandidate.needed_evidence?.length ? selectedCandidate.needed_evidence.map(label).join(', ') : t('common.none')}</div>
              </div>
              {selectedCandidate.evidence_refs.length > 0 ? (
                <div className="space-y-2">
                  <div className="font-bold">{t('evolution.evidenceRefs')}</div>
                  <div className="flex flex-wrap gap-2">
                    {selectedCandidate.evidence_refs.map((refId) => (
                      <button
                        key={refId}
                        type="button"
                        className="tag max-w-full px-2 py-1 text-xs"
                        onClick={() => void loadRefPreview(refId)}
                      >
                        <span className="break-all">{refId}</span>
                      </button>
                    ))}
                  </div>
                </div>
              ) : null}
              {selectedDecision ? (
                <div className="space-y-2">
                  <div className="font-bold">{t('evolution.decisionPayload')}</div>
                  <JsonPreview value={selectedDecision} />
                </div>
              ) : null}
              {selectedCandidate.last_recheck_result ? (
                <div className="space-y-2">
                  <div className="font-bold">{t('evolution.lastRecheckResult')}</div>
                  <JsonPreview value={selectedCandidate.last_recheck_result} />
                </div>
              ) : null}
            </section>
          ) : null}

          {selectedAction ? (
            <section className="space-y-3 text-sm">
              <div className="flex items-center justify-between gap-3">
                <h3 className="font-bold">{t('evolution.selectedAction')}</h3>
                <span className={statusTone(selectedAction.commit_status)}>{label(selectedAction.commit_status)}</span>
              </div>
              <div className="font-mono text-xs break-all">{selectedAction.action_id}</div>
              <div className="space-y-2">
                <div><strong>{t('evolution.skillId')}</strong> <span className="font-mono break-all">{selectedAction.skill_id || t('common.none')}</span></div>
                <div><strong>{t('evolution.targetDir')}</strong> <span className="break-all">{selectedAction.active_target_dir}</span></div>
                <div><strong>{t('evolution.stagingDir')}</strong> <span className="break-all">{selectedAction.staging_dir}</span></div>
                <div><strong>{t('evolution.changedFiles')}</strong> {selectedAction.changed_files.length ? selectedAction.changed_files.join(', ') : t('common.none')}</div>
                {selectedAction.failure_reason ? (
                  <div className="text-danger"><strong>{t('evolution.failure')}</strong> {selectedAction.failure_reason}</div>
                ) : null}
              </div>
              <JsonPreview value={selectedAction} />
            </section>
          ) : null}

          {selectedRef ? (
            <section className="space-y-2 text-sm">
              <div className="font-bold">{t('evolution.refPreview')}</div>
              <div className="font-mono text-xs break-all">{selectedRef.ref_id}</div>
              <pre className="field-surface max-h-[260px] overflow-auto p-3 text-xs whitespace-pre-wrap">{selectedRef.content}</pre>
            </section>
          ) : null}
        </aside>
      </section>
      <details className="panel-surface p-5 evolution-settings"><summary>{t('evolution.checkSettings')}<span className="block text-xs text-muted">{intervalSummary || t('common.loading')} · {curatorSummary || t('common.loading')}</span></summary><div className="space-y-6 mt-4"><EvolutionIntervalControl onSummary={setIntervalSummary} /><CuratorSettings onSummary={setCuratorSummary} /></div></details>
      <dialog ref={confirmation} className="modal" aria-labelledby="reject-title">
        <h2 id="reject-title">{t('evolution.confirmReject')}</h2>
        <p className="text-muted mt-3">{t('evolution.rejectExplanation')}</p>
        <p className="font-mono text-sm break-all mt-3">{rejectTarget?.candidate_id}</p>
        <div className="flex flex-wrap justify-end gap-3 mt-6"><button type="button" autoFocus className="btn-outline" onClick={() => confirmation.current?.close()}>{t('common.cancel')}</button><button type="button" className="btn-danger" disabled={!rejectTarget || Boolean(busyCandidateId)} onClick={() => { if (rejectTarget) { confirmation.current?.close(); void rejectCandidate(rejectTarget); } }}>{t('evolution.reject')}</button></div>
      </dialog>
    </div>
  );
}
