import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import ForceGraph2D from 'react-force-graph-2d';
import type { SkillGraphNode } from '../../hooks/useSkillEvolutionGraphData';

interface SkillGraphLink {
  source: string;
  target: string;
}

interface SkillEvolutionGraphProps {
  graphData: {
    nodes: SkillGraphNode[];
    links: SkillGraphLink[];
  };
  selectedNodeId?: string | null;
  onNodeClick: (node: SkillGraphNode) => void;
  onBackgroundClick?: () => void;
}



export default function SkillEvolutionGraph({
  graphData,
  selectedNodeId,
  onNodeClick,
  onBackgroundClick,
}: SkillEvolutionGraphProps) {
  const { t } = useTranslation();
  const graphContainerRef = useRef<HTMLDivElement>(null);
  const fgRef = useRef<any>(null);
  const [graphDim, setGraphDim] = useState({ width: 0, height: 0 });
  const [colors, setColors] = useState({ background: '#121615', ink: '#E6EDE8', primary: '#D9EE74', muted: '#A3B0A6', border: '#4B5B4E' });
  useEffect(() => {
    const update = () => { const css = getComputedStyle(document.documentElement); setColors({ background: css.getPropertyValue('--color-bg-page').trim(), ink: css.getPropertyValue('--color-ink').trim(), primary: css.getPropertyValue('--color-primary').trim(), muted: css.getPropertyValue('--color-muted').trim(), border: css.getPropertyValue('--color-border-dark').trim() }); };
    update(); const observer = new MutationObserver(update); observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] }); return () => observer.disconnect();
  }, []);
  const forceConfigured = useRef(false);

  useEffect(() => {
    if (!graphContainerRef.current) {
      return;
    }

    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) {
        return;
      }
      const { width, height } = entry.contentRect;
      if (width > 0 && height > 0) {
        setGraphDim({ width, height });
      }
    });

    observer.observe(graphContainerRef.current);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!fgRef.current || forceConfigured.current) {
      return;
    }
    forceConfigured.current = true;

    const fg = fgRef.current;
    fg.d3Force('charge')?.strength(-100);
    fg.d3Force('link')?.distance(40);
    fg.d3Force('center')?.strength(0.05);
  }, [graphDim]);

  const paintNode = useCallback((node: object, ctx: CanvasRenderingContext2D, globalScale: number) => {
    const graphNode = node as SkillGraphNode;
    const baseRadius = 7 + graphNode.usageRatio * 7;
    const fontSize = 12 / globalScale;
    const x = graphNode.x ?? 0;
    const y = graphNode.y ?? 0;
    const isSelected = graphNode.id === selectedNodeId;

    const nodeColor = graphNode.isActive ? colors.primary : colors.muted;
    ctx.beginPath();
    ctx.arc(x, y, baseRadius + 1.5, 0, 2 * Math.PI, false);
    ctx.fillStyle = colors.background;
    ctx.fill();

    ctx.beginPath();
    ctx.arc(x, y, baseRadius, 0, 2 * Math.PI, false);
    ctx.fillStyle = nodeColor;
    ctx.shadowBlur = 0;
    ctx.fill();
    ctx.shadowBlur = 0;

    ctx.beginPath();
    ctx.arc(x, y, Math.max(2.6, baseRadius * 0.45), 0, 2 * Math.PI, false);
    ctx.fillStyle = colors.background;
    ctx.fill();

    if (isSelected) {
      ctx.beginPath();
      ctx.arc(x, y, baseRadius + 4, 0, 2 * Math.PI, false);
      ctx.strokeStyle = colors.ink;
      ctx.lineWidth = 2 / globalScale;
      ctx.stroke();
    }

    ctx.font = `${fontSize}px ui-monospace`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'top';
    ctx.fillStyle = colors.ink;
    ctx.fillText(graphNode.name, x, y + baseRadius + 5 / globalScale);
  }, [selectedNodeId, colors]);

  const paintLink = useCallback((link: object, ctx: CanvasRenderingContext2D) => {
    const source = (link as any).source as SkillGraphNode | undefined;
    const target = (link as any).target as SkillGraphNode | undefined;
    if (!source || !target) {
      return;
    }

    const sx = source.x;
    const sy = source.y;
    const tx = target.x;
    const ty = target.y;
    if (sx === undefined || sy === undefined || tx === undefined || ty === undefined) {
      return;
    }

    const dx = tx - sx;
    const dy = ty - sy;
    const dist = Math.hypot(dx, dy) || 1;
    const nx = -dy / dist;
    const ny = dx / dist;

    const curveKey = `${source.id}->${target.id}`;
    let hash = 0;
    for (let i = 0; i < curveKey.length; i += 1) {
      hash = ((hash << 5) - hash + curveKey.charCodeAt(i)) | 0;
    }
    const curveSign = hash % 2 === 0 ? 1 : -1;
    const baseOffset = Math.min(14, dist * 0.08) * curveSign;

    const c1x = sx + dx * 0.33 + nx * baseOffset;
    const c1y = sy + dy * 0.33 + ny * baseOffset;
    const c2x = sx + dx * 0.67 + nx * baseOffset;
    const c2y = sy + dy * 0.67 + ny * baseOffset;

    ctx.save();
    ctx.lineCap = 'round';

    ctx.beginPath();
    ctx.moveTo(sx, sy);
    ctx.bezierCurveTo(c1x, c1y, c2x, c2y, tx, ty);
    ctx.strokeStyle = colors.border;
    ctx.lineWidth = 1.5;
    ctx.stroke();
    ctx.restore();
  }, [colors]);

  if (graphData.nodes.length === 0) {
    return <div className="text-sm text-muted p-4">{t('graph.noGraphData')}</div>;
  }

  return (
    <div className="graph-canvas" ref={graphContainerRef}>
      {graphDim.width > 0 && graphDim.height > 0 ? (
        <ForceGraph2D
          ref={fgRef}
          backgroundColor={colors.background}
          onEngineStop={() => { if (graphData.nodes.length === 1) { fgRef.current?.centerAt(0, 0, 0); fgRef.current?.zoom(1.5, 0); } else { fgRef.current?.zoomToFit(300, 45); } }}
          width={graphDim.width}
          height={graphDim.height}
          graphData={graphData}
          cooldownTicks={120}
          nodeRelSize={6}
          maxZoom={2.3}
          nodeLabel={(node) => {
            const graphNode = node as SkillGraphNode;
            return [
              graphNode.name,
              t('graph.tooltipScore', { value: graphNode.score.toFixed(1) }),
              t('graph.tooltipGeneration', { value: graphNode.generation }),
              t('graph.tooltipOrigin', { value: graphNode.origin }),
            ].join('\n');
          }}
          onNodeClick={(node) => {
            const graphNode = node as SkillGraphNode;
            if (fgRef.current && typeof graphNode.x === 'number' && typeof graphNode.y === 'number') {
              fgRef.current.centerAt(graphNode.x, graphNode.y, 600);
              fgRef.current.zoom(2.3, 600);
            }
            onNodeClick(graphNode);
          }}
          onBackgroundClick={() => onBackgroundClick?.()}
          onNodeHover={(node) => {
            document.body.style.cursor = node ? 'pointer' : 'default';
          }}
          nodeCanvasObject={paintNode}
          linkCanvasObject={paintLink}
          linkCanvasObjectMode={() => 'replace'}
          d3AlphaDecay={0.02}
          d3VelocityDecay={0.3}
          warmupTicks={80}
        />
      ) : null}
    </div>
  );
}
