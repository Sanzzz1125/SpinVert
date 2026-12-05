import { useCallback } from "react";
import { useWindowDrag } from "./useWindowDrag";

export function App() {
  const onClick = useCallback(() => {
    // Phase 2: reveal the last output. For now a click does nothing.
  }, []);
  const drag = useWindowDrag(onClick);

  return (
    <main className="stage">
      <div className="core" {...drag}>
        <span className="core-label">Drop</span>
      </div>
    </main>
  );
}
