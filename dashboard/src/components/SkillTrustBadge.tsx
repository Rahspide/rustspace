import { useTranslation } from 'react-i18next';
import type { Skill } from '../api';

type TrustFields = Pick<Skill, 'trust_state' | 'trust_successes' | 'trust_failures'>;

export default function SkillTrustBadge({ skill, showCounts = false }: { skill: TrustFields; showCounts?: boolean }) {
  const { t } = useTranslation();
  if (skill.trust_state !== 'trusted' && skill.trust_state !== 'provisional') return null;

  const hasSuccesses = typeof skill.trust_successes === 'number';
  const hasFailures = typeof skill.trust_failures === 'number';
  const counts = [
    hasSuccesses ? t('trust.successes', { count: skill.trust_successes }) : '',
    hasFailures ? t('trust.failures', { count: skill.trust_failures }) : '',
  ].filter(Boolean).join(' · ');
  const hint = skill.trust_state === 'trusted' && hasSuccesses
    ? t('trust.trustedHint', { count: skill.trust_successes })
    : t(skill.trust_state === 'trusted' ? 'trust.trustedUnknownHint' : 'trust.provisionalHint');

  return (
    <span className="inline-flex flex-wrap items-center gap-x-2 gap-y-1">
      <span className={`tag trust-badge trust-${skill.trust_state}`} title={[hint, counts].filter(Boolean).join(' · ')}>
        {t(`trust.${skill.trust_state}`)}
      </span>
      {showCounts && counts ? <span className="text-xs text-muted">{counts}</span> : null}
    </span>
  );
}
