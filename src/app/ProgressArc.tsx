const R = 66;
const CIRCUMFERENCE = 2 * Math.PI * R;

/** Ring around the core: determinate when `value` is 0..1, spinning when null. */
export function ProgressArc({ value }: { value: number | null }) {
  const indeterminate = value === null;
  const offset = indeterminate ? CIRCUMFERENCE * 0.75 : CIRCUMFERENCE * (1 - value);
  return (
    <svg className="progress" width="150" height="150" viewBox="-75 -75 150 150" aria-hidden="true">
      <circle className="progress-track" r={R} />
      <circle
        className={indeterminate ? "progress-bar spinning" : "progress-bar"}
        r={R}
        strokeDasharray={CIRCUMFERENCE}
        strokeDashoffset={offset}
      />
    </svg>
  );
}
