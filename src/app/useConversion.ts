import { useCallback, useEffect, useRef, useState } from "react";
import { convertBatch, downloadModels, formatBytes, missingModels, showToast, type BatchResult } from "../shared/api";

export type Job =
  | { phase: "idle" }
  | { phase: "working"; label: string; count: number; progress: number | null; detail: string | null }
  | { phase: "needs-model"; label: string; bytes: number; paths: string[]; format: string }
  | { phase: "downloading"; label: string; progress: number | null }
  | { phase: "done"; label: string; result: BatchResult }
  | { phase: "failed"; label: string; message: string };

/** How long a finished result stays in the core. */
const RESULT_MS = 6000;

export function useConversion() {
  const [job, setJob] = useState<Job>({ phase: "idle" });
  const run = useRef(0);
  const timer = useRef<number | undefined>(undefined);

  const convert = useCallback((paths: string[], format: string, label: string) => {
    const id = ++run.current;
    window.clearTimeout(timer.current);
    setJob({ phase: "working", label, count: paths.length, progress: null, detail: null });

    const finish = (next: Job) => {
      if (id !== run.current) return;
      setJob(next);
      // The circle only has room for a few words; the toast shows the whole reason.
      if (next.phase === "failed") {
        void showToast({ title: `Couldn't convert to ${label}`, detail: next.message, reveal: null, ok: false });
      }
      timer.current = window.setTimeout(() => {
        if (id === run.current) setJob({ phase: "idle" });
      }, RESULT_MS);
    };

    convertBatch(paths, format, label, (p) => {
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
          void showToast(toastSummary(result, label));
        }
      })
      .catch((e: unknown) => finish({ phase: "failed", label, message: String(e) }));
  }, []);

  /** Check for missing AI models first; ask before downloading anything. */
  const start = useCallback(
    (paths: string[], format: string, label: string) => {
      const id = ++run.current;
      void missingModels(format).then((missing) => {
        if (id !== run.current) return;
        if (missing.length === 0) return convert(paths, format, label);
        const bytes = missing.reduce((n, m) => n + m.bytes, 0);
        window.clearTimeout(timer.current);
        setJob({ phase: "needs-model", label, bytes, paths, format });
        // Unanswered prompts go away on their own.
        timer.current = window.setTimeout(() => {
          if (id === run.current) setJob({ phase: "idle" });
        }, 15000);
      });
    },
    [convert],
  );

  /** The user agreed: download, then run the conversion that asked for it. */
  const acceptDownload = useCallback(() => {
    setJob((j) => {
      if (j.phase !== "needs-model") return j;
      const { paths, format, label } = j;
      const id = ++run.current;
      window.clearTimeout(timer.current);
      downloadModels(format, (p) => {
        if (id !== run.current) return;
        setJob({ phase: "downloading", label, progress: p.done / Math.max(p.total, 1) });
      })
        .then(() => {
          if (id === run.current) convert(paths, format, label);
        })
        .catch((e: unknown) => {
          if (id !== run.current) return;
          setJob({ phase: "failed", label, message: String(e) });
          timer.current = window.setTimeout(() => setJob({ phase: "idle" }), RESULT_MS);
        });
      return { phase: "downloading", label, progress: null };
    });
  }, [convert]);

  const dismiss = useCallback(() => {
    run.current++;
    window.clearTimeout(timer.current);
    setJob({ phase: "idle" });
  }, []);

  useEffect(() => () => window.clearTimeout(timer.current), []);
  return { job, start, dismiss, acceptDownload };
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

/** The before/after summary shown in the toast window. */
export function toastSummary(r: BatchResult, label: string) {
  const n = r.outputs.length;
  const title = `${n} ${n === 1 ? "file" : "files"} → ${label}`;
  let detail: string;
  if (r.errors.length) {
    detail = `${r.errors.length} failed: ${r.errors[0].message}`;
  } else if (r.bytesBefore && r.bytesAfter) {
    const saved = Math.round((1 - r.bytesAfter / r.bytesBefore) * 100);
    const change = saved > 0 ? ` · saved ${saved}%` : "";
    detail = `${formatBytes(r.bytesBefore)} → ${formatBytes(r.bytesAfter)}${change}`;
  } else {
    detail = r.note ?? "Saved next to the original";
  }
  if (r.note && !r.errors.length && r.bytesBefore) detail += ` · ${r.note}`;
  return { title, detail, reveal: r.outputs[0] ?? null, ok: r.errors.length === 0 };
}
