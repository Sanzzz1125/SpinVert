import { useCallback, useRef } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

/** Movement (CSS px) after which a press becomes a window drag instead of a click. */
const DRAG_THRESHOLD = 3;

/**
 * Press-and-move moves the window; press-and-release without moving is a click.
 * Returns pointer handlers to spread on the element that acts as the handle.
 */
export function useWindowDrag(onClick: () => void) {
  const start = useRef<{ x: number; y: number } | null>(null);
  const dragging = useRef(false);

  const onPointerDown = useCallback((e: React.PointerEvent) => {
    if (e.button !== 0) return;
    start.current = { x: e.screenX, y: e.screenY };
    dragging.current = false;
  }, []);

  const onPointerMove = useCallback((e: React.PointerEvent) => {
    const s = start.current;
    if (!s || dragging.current || (e.buttons & 1) === 0) return;
    if (Math.hypot(e.screenX - s.x, e.screenY - s.y) > DRAG_THRESHOLD) {
      dragging.current = true;
      start.current = null;
      void getCurrentWindow().startDragging();
    }
  }, []);

  const onPointerUp = useCallback(() => {
    const wasClick = start.current !== null && !dragging.current;
    start.current = null;
    dragging.current = false;
    if (wasClick) onClick();
  }, [onClick]);

  return { onPointerDown, onPointerMove, onPointerUp };
}
