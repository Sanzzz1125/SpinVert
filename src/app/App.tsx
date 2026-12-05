import { useCallback, useEffect, useMemo, useState } from "react";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Ring } from "../rings/Ring";
import { isTarget, type Item } from "../rings/rings";
import { formatBytes } from "../shared/api";
import { ProgressArc } from "./ProgressArc";
import { doneSummary, useConversion } from "./useConversion";
import { usePastePicker } from "./usePastePicker";
import { useRingDrag } from "./useRingDrag";
import { useWindowDrag } from "./useWindowDrag";

const plain = (label: string) => label.replace("\n", " ");
const files = (n: number) => (n === 1 ? "1 file" : `${n} files`);
const MAC = navigator.userAgent.includes("Mac OS");
const WINDOWS = navigator.userAgent.includes("Windows");
/** Discoverability: how to reach the compress ring on this platform. */
const ALT_HINT = MAC ? " · hold ⌥" : WINDOWS ? " · hold Alt" : "";

export function App() {
  const { job, start, dismiss, acceptDownload } = useConversion();

  const onDrop = useCallback(
    (paths: string[], item: Item) => start(paths, item.id, plain(item.label)),
    [start],
  );
  const drag = useRingDrag(onDrop);
  const onPasteError = useCallback((message: string) => setPasteError(message), []);
  const [pasteError, setPasteError] = useState<string | null>(null);
  useEffect(() => {
    if (!pasteError) return;
    const t = window.setTimeout(() => setPasteError(null), 3000);
    return () => window.clearTimeout(t);
  }, [pasteError]);
  const picker = usePastePicker(onDrop, onPasteError);
  // A drag wins over a paste picker if both happen.
  const nav = drag.nav ?? picker.nav;
  const fileCount = drag.nav ? drag.fileCount : picker.count;
  const { estimates, bytesBefore } = drag;

  // Size estimates under each compress slice.
  const subs = useMemo(() => {
    if (nav?.view.ring.id !== "compress") return undefined;
    const out: Record<string, string> = {};
    for (const item of nav.view.ring.items) {
      if (item.back) continue;
      const bytes = estimates[item.id];
      out[item.id] = bytes === undefined ? "…" : bytes === null ? "—" : formatBytes(bytes);
    }
    return out;
  }, [nav, estimates]);

  const onClick = useCallback(() => {
    if (job.phase === "needs-model") {
      acceptDownload();
    } else if (job.phase === "done") {
      void revealItemInDir(job.result.outputs[0]);
      dismiss();
    } else if (job.phase === "failed") {
      dismiss();
    }
  }, [job, dismiss, acceptDownload]);
  const windowDrag = useWindowDrag(onClick);

  let title = "Drop";
  let sub: string | null = null;
  let tooltip: string | undefined;
  let state = "";
  if (nav) {
    const hovered = nav.hovered === null ? undefined : nav.view.ring.items[nav.hovered];
    const estimate = hovered ? estimates[hovered.id] : undefined;
    if (isTarget(hovered) && typeof estimate === "number" && bytesBefore > 0) {
      // Big: the result. Small: what it saves.
      title = formatBytes(estimate);
      const saved = Math.round((1 - estimate / bytesBefore) * 100);
      sub = saved > 0 ? `−${saved}% of ${formatBytes(bytesBefore)}` : "already compact";
    } else {
      title = isTarget(hovered) ? `→ ${plain(hovered.label)}` : nav.view.ring.name;
      sub = files(fileCount) + (nav.view.ring.id === "lobby" ? ALT_HINT : "");
    }
  } else if (pasteError) {
    title = "Can't paste";
    sub = pasteError;
    state = "failed";
  } else if (job.phase === "working") {
    title = `→ ${job.label}`;
    sub = job.detail ?? files(job.count);
    state = "working";
  } else if (job.phase === "needs-model") {
    title = `Get ${formatBytes(job.bytes)}?`;
    sub = "one-time AI download · click";
    tooltip = "This feature needs an AI model. It downloads once, then works offline.";
    state = "prompt";
  } else if (job.phase === "downloading") {
    title = "Downloading";
    sub = job.progress === null ? "AI model" : `${Math.round(job.progress * 100)}%`;
    state = "working";
  } else if (job.phase === "done") {
    title = "Done ✓";
    sub = doneSummary(job.result);
    tooltip = job.result.errors.map((e) => e.message).join("\n") || "Click to show in folder";
    state = "done";
  } else if (job.phase === "failed") {
    title = "Couldn't convert";
    sub = job.message;
    tooltip = job.message;
    state = "failed";
  }

  return (
    <main
      className="stage"
      onPointerMove={picker.active ? picker.onPointerMove : undefined}
      onClick={picker.active ? picker.onClick : undefined}
    >
      {nav && <Ring view={nav.view} hovered={nav.hovered} subs={subs} />}
      {!nav && (job.phase === "working" || job.phase === "downloading") && (
        <ProgressArc value={job.progress} />
      )}
      <div className={["core", nav && "dragging", state].filter(Boolean).join(" ")} title={tooltip} {...(picker.active ? {} : windowDrag)}>
        <span className={title.length > 10 ? "core-title long" : "core-title"}>{title}</span>
        {sub && <span className="core-sub">{sub}</span>}
      </div>
    </main>
  );
}
