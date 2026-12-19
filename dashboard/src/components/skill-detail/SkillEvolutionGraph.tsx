import { useEffect, useMemo, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import type { SkillGraphNode } from '../../hooks/useSkillEvolutionGraphData';
import '../../pages/Skills.css';

interface Props {
  graphData: { nodes: SkillGraphNode[]; links: { source: string; target: string }[] };
  selectedNodeId?: string | null;
  onNodeClick: (node: SkillGraphNode) => void;
  onBackgroundClick?: () => void;
}

export default function SkillEvolutionGraph({ graphData, selectedNodeId, onNodeClick, onBackgroundClick }: Props) {
  const { t } = useTranslation();
  const canvas = useRef<HTMLCanvasElement>(null);
  const nodes = useMemo(() => [...graphData.nodes].sort((a, b) => a.generation - b.generation || a.name.localeCompare(b.name)), [graphData]);
  const byId = new Map(nodes.map(node => [node.id, node]));
  const incoming = (id: string) => graphData.links.filter(edge => edge.target === id);
  const roots = nodes.filter(node => incoming(node.id).length === 0);
  const chain = useMemo(() => {
    if (!nodes.length || nodes.length > 5 || roots.length !== 1 || graphData.links.length !== nodes.length - 1) return null;
    const ordered: SkillGraphNode[] = [];
    let next: SkillGraphNode | undefined = roots[0];
    while (next && !ordered.includes(next)) {
      ordered.push(next);
      const outgoing = graphData.links.filter(edge => edge.source === next!.id);
      if (outgoing.length > 1 || incoming(next.id).length > 1) return null;
      next = byId.get(outgoing[0]?.target);
    }
    return ordered.length === nodes.length ? ordered : null;
  }, [graphData, nodes]);
  const height = Math.max(220, nodes.length * 72 + 28);
  useEffect(() => {
    const element = canvas.current;
    if (!element || chain) return;
    const draw = () => {
      const width = element.parentElement?.clientWidth ?? 300;
      const ratio = window.devicePixelRatio || 1;
      element.width = width * ratio; element.height = height * ratio;
      element.style.width = `${width}px`; element.style.height = `${height}px`;
      const ctx = element.getContext('2d');
      if (!ctx) return;
      ctx.scale(ratio, ratio);
      const css = getComputedStyle(document.documentElement);
      const ink = css.getPropertyValue('--color-ink').trim();
      const muted = css.getPropertyValue('--color-muted').trim();
      const primary = css.getPropertyValue('--color-primary').trim();
      const border = css.getPropertyValue('--color-border-dark').trim();
      // Fixed non-overlapping label rows: each node owns 72px and the full remaining width.
      const x = Math.min(110, width * .27);
      const y = (id: string) => nodes.findIndex(node => node.id === id) * 72 + 38;
      graphData.links.forEach((edge, index) => {
        if (!byId.has(edge.source) || !byId.has(edge.target)) return;
        const sy = y(edge.source), ty = y(edge.target);
        const lane = 16 + (index % 8) * 8;
        ctx.strokeStyle = border; ctx.lineWidth = 1.5;
        ctx.beginPath(); ctx.moveTo(x - 9, sy); ctx.lineTo(lane, sy); ctx.lineTo(lane, ty); ctx.lineTo(x - 12, ty); ctx.stroke();
        ctx.beginPath(); ctx.moveTo(x - 18, ty - 4); ctx.lineTo(x - 12, ty); ctx.lineTo(x - 18, ty + 4); ctx.stroke();
      });
      nodes.forEach(node => {
        const cy = y(node.id);
        ctx.fillStyle = node.isActive ? primary : muted;
        ctx.beginPath(); ctx.arc(x, cy, 7, 0, Math.PI * 2); ctx.fill();
        if (selectedNodeId === node.id) { ctx.strokeStyle = ink; ctx.beginPath(); ctx.arc(x, cy, 11, 0, Math.PI * 2); ctx.stroke(); }
        ctx.fillStyle = ink; ctx.font = '13px ui-monospace';
        let label = node.name;
        while (label.length && ctx.measureText(label).width > width - x - 40) label = label.slice(0, -1);
        if (label !== node.name) label = label.slice(0, -1) + '…';
        ctx.fillText(label, x + 20, cy + 4);
        ctx.fillStyle = muted; ctx.font = '12px sans-serif';
        ctx.fillText(t('graph.tooltipGeneration', { value: node.generation }), x + 20, cy + 24);
      });
    };
    draw(); const observer = new ResizeObserver(draw); observer.observe(element.parentElement!);
    const theme = new MutationObserver(draw); theme.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
    return () => { observer.disconnect(); theme.disconnect(); };
  }, [nodes, graphData, chain, height, selectedNodeId, t]);
  const versionButton = (node: SkillGraphNode) => <button type="button" className="graph-version" aria-pressed={selectedNodeId === node.id} onClick={() => onNodeClick(node)}>{node.name}</button>;
  if (!nodes.length) return <p className="graph-empty" role="status">{t('graph.noVersions')}</p>;
  return <div className="graph-content">
    <p className="graph-legend"><strong>{t('graph.legend')}</strong> {t('graph.legendDescription')}</p>
    <div className="graph-visual">
      {chain ? <ol className="graph-chain">{chain.map(node => <li key={node.id}><span className={`graph-dot ${node.isActive ? 'graph-dot-active' : ''}`} />{versionButton(node)}<span>{t('graph.tooltipGeneration', { value: node.generation })} · {t(node.isActive ? 'common.active' : 'common.inactive')}</span></li>)}</ol> : <canvas ref={canvas} role="img" aria-label={t('graph.canvasDescription')} onClick={event => {
        const rect = event.currentTarget.getBoundingClientRect();
        const x = event.clientX - rect.left;
        const y = event.clientY - rect.top;
        const index = Math.round((y - 38) / 72);
        const nodeX = Math.min(110, rect.width * .27);
        if (nodes[index] && x >= nodeX - 12 && x <= rect.width - 12 && Math.abs(y - (index * 72 + 38)) <= 24) onNodeClick(nodes[index]);
        else onBackgroundClick?.();
      }} onMouseMove={event => {
        const index = Math.round((event.clientY - event.currentTarget.getBoundingClientRect().top - 38) / 72);
        event.currentTarget.title = nodes[index]?.name ?? '';
      }} />}
    </div>
    <div className="graph-text"><h3>{t('graph.textView')}</h3>
      <table className="graph-table"><thead><tr><th>{t('graph.parent')}</th><th>{t('graph.child')}</th><th>{t('graph.generation')}</th><th>{t('graph.status')}</th><th>{t('graph.usage')}</th></tr></thead><tbody>{nodes.flatMap(node => {
        const parents = incoming(node.id);
        return (parents.length ? parents : [{ source: '', target: node.id }]).map(edge => <tr key={`${edge.source}-${node.id}`}><td data-label={t('graph.parent')}>{byId.get(edge.source) ? versionButton(byId.get(edge.source)!) : edge.source || t('graph.root')}</td><td data-label={t('graph.child')}>{versionButton(node)}</td><td data-label={t('graph.generation')}>{node.generation}</td><td data-label={t('graph.status')}>{t(node.isActive ? 'common.active' : 'common.inactive')}</td><td data-label={t('graph.usage')}>{node.totalSelections}</td></tr>);
      })}</tbody></table>
    </div>
  </div>;
}
