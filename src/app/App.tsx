import { useCallback, useEffect, useRef, useState } from "react";
import { Ring } from "../rings/Ring";
import { isTarget, type Item } from "../rings/rings";
import { useRingDrag } from "./useRingDrag";
import { useWindowDrag } from "./useWindowDrag";

/** How long the "→ PNG" confirmation stays in the core after a drop. */
const FLASH_MS = 1600;

export function App() {
  const [flash, setFlash] = useState<{ label: string; count: number } | null>(null);
  const flashTimer = useRef<number | undefined>(undefined);

  const onDrop = useCallback((paths: string[], item: Item) => {
    // Phase 2 replaces this with convert_batch.
    console.log("[spinvert] convert", { paths, format: item.id });
    setFlash({ label: item.label.replace("\n", " "), count: paths.length });
    window.clearTimeout(flashTimer.current);
    flashTimer.current = window.setTimeout(() => setFlash(null), FLASH_MS);
  }, []);
  useEffect(() => () => window.clearTimeout(flashTimer.current), []);

  const { nav, fileCount } = useRingDrag(onDrop);
  const drag = useWindowDrag(useCallback(() => {}, []));

  let title = "Drop";
  let sub: string | null = null;
  if (nav) {
    const hovered = nav.hovered === null ? undefined : nav.view.ring.items[nav.hovered];
    title = isTarget(hovered) ? `→ ${hovered.label.replace("\n", " ")}` : nav.view.ring.name;
    sub = fileCount === 1 ? "1 file" : `${fileCount} files`;
  } else if (flash) {
    title = `→ ${flash.label}`;
    sub = flash.count === 1 ? "1 file" : `${flash.count} files`;
  }

  return (
    <main className="stage">
      {nav && <Ring view={nav.view} hovered={nav.hovered} />}
      <div className={nav ? "core dragging" : "core"} {...drag}>
        <span className={title.length > 10 ? "core-title long" : "core-title"}>{title}</span>
        {sub && <span className="core-sub">{sub}</span>}
      </div>
    </main>
  );
}
