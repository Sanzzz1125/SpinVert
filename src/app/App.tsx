import { useCallback } from "react";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Ring } from "../rings/Ring";
import { isTarget, type Item } from "../rings/rings";
import { ProgressArc } from "./ProgressArc";
import { doneSummary, useConversion } from "./useConversion";
import { useRingDrag } from "./useRingDrag";
import { useWindowDrag } from "./useWindowDrag";

const plain = (label: string) => label.replace("\n", " ");
const files = (n: number) => (n === 1 ? "1 file" : `${n} files`);

export function App() {
  const { job, start, dismiss } = useConversion();

  const onDrop = useCallback(
    (paths: string[], item: Item) => start(paths, item.id, plain(item.label)),
    [start],
  );
  const { nav, fileCount } = useRingDrag(onDrop);

  const onClick = useCallback(() => {
    if (job.phase === "done") {
      void revealItemInDir(job.result.outputs[0]);
      dismiss();
    } else if (job.phase === "failed") {
      dismiss();
    }
  }, [job, dismiss]);
  const drag = useWindowDrag(onClick);

  let title = "Drop";
  let sub: string | null = null;
  let tooltip: string | undefined;
  let state = "";
  if (nav) {
    const hovered = nav.hovered === null ? undefined : nav.view.ring.items[nav.hovered];
    title = isTarget(hovered) ? `→ ${plain(hovered.label)}` : nav.view.ring.name;
    sub = files(fileCount);
  } else if (job.phase === "working") {
    title = `→ ${job.label}`;
    sub = job.detail ?? files(job.count);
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
    <main className="stage">
      {nav && <Ring view={nav.view} hovered={nav.hovered} />}
      {!nav && job.phase === "working" && <ProgressArc value={job.progress} />}
      <div className={["core", nav && "dragging", state].filter(Boolean).join(" ")} title={tooltip} {...drag}>
        <span className={title.length > 10 ? "core-title long" : "core-title"}>{title}</span>
        {sub && <span className="core-sub">{sub}</span>}
      </div>
    </main>
  );
}
