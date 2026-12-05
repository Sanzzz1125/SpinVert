import { useCallback, useEffect, useRef, useState } from "react";
import { convertBatch, formatBytes, type BatchResult } from "../shared/api";

export type Job =
  | { phase: "idle" }
  | { phase: "working"; label: string; count: number; progress: number | null; detail: string | null }
  | { phase: "done"; label: string; result: BatchResult }
  | { phase: "failed"; label: string; message: string };

/** How long a finished result stays in the core. */
const RESULT_MS = 6000;

export function useConversion() {
  const [job, setJob] = useState<Job>({ phase: "idle" });
  const run = useRef(0);
  const timer = useRef<number | undefined>(undefined);

  const start = useCallback((paths: string[], format: string, label: string) => {
    const id = ++run.current;
    window.clearTimeout(timer.current);
    setJob({ phase: "working", label, count: paths.length, progress: null, detail: null });

    const finish = (next: Job) => {
      if (id !== run.current) return;
      setJob(next);
      timer.current = window.setTimeout(() => {
        if (id === run.current) setJob({ phase: "idle" });
      }, RESULT_MS);
    };

    convertBatch(paths, format, (p) => {
      if (id !== run.current) return;
      const detail =
        p.unit === "page"
          ? `page ${p.done} of ${p.total}`
          : p.unit === "file"
            ? `${p.done} of ${p.total}`
            : `${Math.round((p.done / Math.max(p.total, 1)) * 100)}%`;
      setJob((j) => (j.phase === "working" ? { ...j, progress: p.done / Math.max(p.total, 1), detail } : j));
    })
      .then((result) => {
        if (result.outputs.length === 0) {
          finish({ phase: "failed", label, message: result.errors[0]?.message ?? "Nothing was converted" });
        } else {
          finish({ phase: "done", label, result });
        }
      })
      .catch((e: unknown) => finish({ phase: "failed", label, message: String(e) }));
  }, []);

  const dismiss = useCallback(() => {
    run.current++;
    window.clearTimeout(timer.current);
    setJob({ phase: "idle" });
  }, []);

  useEffect(() => () => window.clearTimeout(timer.current), []);
  return { job, start, dismiss };
}

/** Second line under "Done". */
export function doneSummary(r: BatchResult): string {
  if (r.errors.length) return `${r.outputs.length} done · ${r.errors.length} failed`;
  if (r.note) return r.note;
  if (r.bytesBefore && r.bytesAfter) {
    return `${formatBytes(r.bytesBefore)} → ${formatBytes(r.bytesAfter)}`;
  }
  return "Click to show";
}
