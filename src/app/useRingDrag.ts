import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { RingNavigator, type NavSnapshot } from "../rings/navigator";
import type { Item } from "../rings/rings";
import { commonKind } from "../shared/fileKinds";

export interface RingDragState {
  /** The ring snapshot while a drag is over the window, else null. */
  nav: NavSnapshot | null;
  fileCount: number;
}

const DEBUG = import.meta.env.VITE_DEBUG_DROP === "1";
// WebView2 reports device pixels; WebKit (macOS) and WebKitGTK report CSS px.
const DEVICE_PIXELS = navigator.userAgent.includes("Windows");

function toCss(p: { x: number; y: number }) {
  const s = DEVICE_PIXELS ? window.devicePixelRatio || 1 : 1;
  return { x: p.x / s, y: p.y / s };
}

/** Tells Rust to keep the whole window hit-testable and shrink the glass. */
const setRingOpen = (open: boolean) => invoke("set_ring_open", { open }).catch(() => {});

/**
 * Wires native file drags to the ring. Re-renders only when the hovered
 * slice or the ring changes, never on every drag-over event.
 */
export function useRingDrag(onDrop: (paths: string[], item: Item) => void): RingDragState {
  const [state, setState] = useState<RingDragState>({ nav: null, fileCount: 0 });
  const navigator = useRef<RingNavigator | null>(null);
  const onDropRef = useRef(onDrop);
  onDropRef.current = onDrop;

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;

    const close = () => {
      navigator.current = null;
      setState({ nav: null, fileCount: 0 });
      void setRingOpen(false);
    };

    getCurrentWebview()
      .onDragDropEvent(({ payload }) => {
        const now = performance.now();
        switch (payload.type) {
          case "enter": {
            const nav = new RingNavigator(commonKind(payload.paths) ?? "lobby");
            const { x, y } = toCss(payload.position);
            nav.move(x, y, now);
            navigator.current = nav;
            setState({ nav: nav.snapshot(), fileCount: payload.paths.length });
            void setRingOpen(true);
            break;
          }
          case "over": {
            const nav = navigator.current;
            if (!nav) return;
            const { x, y } = toCss(payload.position);
            if (DEBUG) debugPoint(x, y);
            if (nav.move(x, y, now)) {
              setState((s) => ({ ...s, nav: nav.snapshot() }));
            }
            break;
          }
          case "drop": {
            const { x, y } = toCss(payload.position);
            const item = navigator.current?.resolveDrop(x, y, now) ?? null;
            if (DEBUG) console.log("[drop]", { x, y, paths: payload.paths, item: item?.id });
            close();
            if (item) onDropRef.current(payload.paths, item);
            break;
          }
          case "leave":
            close();
            break;
        }
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return state;
}

/** VITE_DEBUG_DROP=1: show where Spinvert thinks the cursor is. */
function debugPoint(x: number, y: number) {
  let dot = document.getElementById("debug-dot");
  if (!dot) {
    dot = document.createElement("div");
    dot.id = "debug-dot";
    document.body.appendChild(dot);
  }
  dot.style.transform = `translate(${x - 3}px, ${y - 3}px)`;
  const dx = x - 160;
  const dy = y - 160;
  console.log(
    `[drag] x=${x.toFixed(1)} y=${y.toFixed(1)} dist=${Math.hypot(dx, dy).toFixed(1)} angle=${((Math.atan2(dy, dx) * 180) / Math.PI).toFixed(1)}°`,
  );
}
