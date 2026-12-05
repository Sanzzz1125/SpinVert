import { memo, useMemo, type CSSProperties } from "react";
import { WINDOW_SIZE, sliceShapes, type RingView } from "./rings";

interface Props {
  view: RingView;
  hovered: number | null;
  /** Per-item second lines that override the ring data (e.g. size estimates). */
  subs?: Record<string, string>;
}

/**
 * The radial menu. Slice paths are computed once per view; hovering only
 * toggles a class, and the pop-out is a GPU transform.
 */
export const Ring = memo(function Ring({ view, hovered, subs }: Props) {
  const shapes = useMemo(() => sliceShapes(view), [view]);
  const half = WINDOW_SIZE / 2;

  return (
    <svg
      // Remount on ring change so the entrance animation replays.
      key={`${view.ring.id}:${view.start.toFixed(4)}`}
      className="ring"
      width={WINDOW_SIZE}
      height={WINDOW_SIZE}
      viewBox={`${-half} ${-half} ${WINDOW_SIZE} ${WINDOW_SIZE}`}
      aria-hidden="true"
    >
      {view.ring.items.map((item, i) => {
        const s = shapes[i];
        const category = item.category ?? view.ring.category ?? "neutral";
        const className = [
          "slice",
          `cat-${category}`,
          i === hovered && "hot",
          item.disabled && "disabled",
          item.back && "back",
          item.nav && "nav",
        ]
          .filter(Boolean)
          .join(" ");
        const style = { "--pop-x": `${s.popX}px`, "--pop-y": `${s.popY}px` } as CSSProperties;
        return (
          <g key={item.id} className={className} style={style}>
            <path d={s.d} />
            <SliceLabel x={s.labelX} y={s.labelY} label={item.label} sub={subs?.[item.id] ?? item.sub} />
          </g>
        );
      })}
    </svg>
  );
});

/** Vertically centred one- or two-line label with an optional small sub line. */
function SliceLabel({ x, y, label, sub }: { x: number; y: number; label: string; sub?: string }) {
  const lines = label.split("\n");
  const LINE = 1.15; // em
  const SUB = 1.25; // em, from the last label line
  const height = (lines.length - 1) * LINE + (sub ? SUB : 0);
  // 0.36em drops a cap-height-centred baseline onto the anchor.
  const first = 0.36 - height / 2;
  return (
    <text x={x} y={y}>
      {lines.map((line, i) => (
        <tspan key={i} className="label" x={x} dy={`${i === 0 ? first : LINE}em`}>
          {line}
        </tspan>
      ))}
      {sub && (
        <tspan className="sub" x={x} dy={`${SUB}em`}>
          {sub}
        </tspan>
      )}
    </text>
  );
}
