import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { RingNavigator, type NavSnapshot } from "../rings/navigator";
import { directRingEnabled, type Item, type RingId } from "../rings/rings";
import { compressEstimate, optionKeyDown } from "../shared/api";
import { commonKind } from "../shared/fileKinds";

export interface RingDragState {
  /** The ring snapshot while a drag is over the window, else null. */
  nav: NavSnapshot | null;
  fileCount: number;
  /** Compress level id -> estimated total bytes (null = can't estimate). */
  estimates: Record<string, number | null>;
  bytesBefore: number;
}

const EMPTY: RingDragState = { nav: null, fileCount: 0, estimates: {}, bytesBefore: 0 };
const DEBUG = import.meta.env.VITE_DEBUG_DROP === "1";
// WebView2 reports device pixels; WebKit (macOS) and WebKitGTK report CSS px.
const DEVICE_PIXELS = navigator.userAgent.includes("Windows");
/** How often the Option/Alt key is checked during a drag. */
const KEY_POLL_MS = 80;

function toCss(p: { x: number; y: number }) {
  const s = DEVICE_PIXELS ? window.devicePixelRatio || 1 : 1;
  return { x: p.x / s, y: p.y / s };
}

/** Tells Rust to keep the whole window hit-testable and shrink the glass. */
const setRingOpen = (open: boolean) => invoke("set_ring_open", { open }).catch(() => {});

/**
 * Wires native file drags to the ring. Re-renders only when the hovered
 * slice, the ring or an estimate changes, never on every drag-over event.
 */
export function useRingDrag(onDrop: (paths: string[], item: Item) => void): RingDragState {
  const [state, setState] = useState<RingDragState>(EMPTY);
  const nav = useRef<RingNavigator | null>(null);
  const paths = useRef<string[]>([]);
  const alt = useRef(false);
  const lastPoint = useRef({ x: -1, y: -1 });
  const estimateToken = useRef(0);
  const estimating = useRef(false);
  const onDropRef = useRef(onDrop);
  onDropRef.current = onDrop;

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    let poll: number | undefined;

    const startEstimates = () => {
      if (estimating.current) return;
      estimating.current = true;
      const token = ++estimateToken.current;
      void compressEstimate(paths.current, token, (e) => {
        if (e.token !== estimateToken.current) return;
        setState((s) => ({
          ...s,
          estimates: { ...s.estimates, [e.level]: e.bytes },
          bytesBefore: e.bytesBefore,
        }));
      }).catch(() => {});
    };

    const publish = () => {
      const n = nav.current;
      if (!n) return;
      const snap = n.snapshot();
      if (snap.view.ring.id === "compress") startEstimates();
      setState((s) => ({ ...s, nav: snap }));
    };

    const startRing = (): RingId =>
      alt.current ? "compress" : directRingEnabled() ? "direct" : (commonKind(paths.current) ?? "lobby");

    const close = () => {
      window.clearInterval(poll);
      poll = undefined;
      nav.current = null;
      estimating.current = false;
      estimateToken.current++;
      setState(EMPTY);
      void setRingOpen(false);
    };

    const checkAlt = async () => {
      const down = await optionKeyDown();
      if (!nav.current || down === alt.current) return;
      alt.current = down;
      nav.current = new RingNavigator(startRing());
      const { x, y } = lastPoint.current;
      nav.current.move(x, y, performance.now());
      publish();
    };

    getCurrentWebview()
      .onDragDropEvent(({ payload }) => {
        const now = performance.now();
        switch (payload.type) {
          case "enter": {
            paths.current = payload.paths;
            alt.current = false;
            const point = toCss(payload.position);
            lastPoint.current = point;
            nav.current = new RingNavigator(startRing());
            nav.current.move(point.x, point.y, now);
            setState({ ...EMPTY, fileCount: payload.paths.length });
            publish();
            void setRingOpen(true);
            void checkAlt();
            window.clearInterval(poll);
            poll = window.setInterval(() => void checkAlt(), KEY_POLL_MS);
            break;
          }
          case "over": {
            const n = nav.current;
            if (!n) return;
            const point = toCss(payload.position);
            lastPoint.current = point;
            if (DEBUG) debugPoint(point.x, point.y);
            if (n.move(point.x, point.y, now)) publish();
            break;
          }
          case "drop": {
            const { x, y } = toCss(payload.position);
            const item = nav.current?.resolveDrop(x, y, now) ?? null;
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
      window.clearInterval(poll);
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
