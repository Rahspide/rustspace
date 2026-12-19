import type { TFunction } from 'i18next';
import type { WorkflowSummary } from '../api/types';

export function recordedOutcome(run: WorkflowSummary): 'success' | 'failed' | 'unknown' {
  return outcomeOf(run.recorded_status);
}

export function outcomeOf(recordedStatus: string | null): 'success' | 'failed' | 'unknown' {
  const status = (recordedStatus ?? '').toLowerCase();
  if (['success', 'completed', 'succeeded'].includes(status)) return 'success';
  if (['failed', 'failure', 'error', 'cancelled', 'canceled'].includes(status)) return 'failed';
  return 'unknown';
}

export function stepSuccess(run: WorkflowSummary, t: TFunction, locale: string): string {
  const stats = run.step_statistics;
  if (!run.statistics_measured || !stats?.available || stats.total_steps <= 0 || stats.success_rate === null) return t('workflows.noData');
  return t('workflows.stepCounts', { success: stats.success_count.toLocaleString(locale), total: stats.total_steps.toLocaleString(locale), rate: new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 }).format(stats.success_rate) });
}
