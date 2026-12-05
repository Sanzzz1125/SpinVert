import { StrictMode, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import type { ToastSummary } from "../shared/api";
import "./toast.css";

/** How long the toast stays unless hovered. */
const SHOW_MS = 6000;

function Toast() {
  const [summary, setSummary] = useState<ToastSummary | null>(null);
  const [key, setKey] = useState(0);
  const timer = useRef<number | undefined>(undefined);
  const hide = () => {
    window.clearTimeout(timer.current);
    void invoke("hide_toast");
  };
  const arm = () => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(hide, SHOW_MS);
  };

  useEffect(() => {
    const un = listen<ToastSummary>("toast", (e) => {
      setSummary(e.payload);
      setKey((k) => k + 1);
      arm();
    });
    return () => {
      void un.then((f) => f());
    };
  }, []);

  if (!summary) return null;
  return (
    <div key={key} className={summary.ok ? "toast" : "toast warn"} onMouseEnter={() => window.clearTimeout(timer.current)} onMouseLeave={arm}>
      <div className="toast-icon">{summary.ok ? "✓" : "!"}</div>
      <div className="toast-text">
        <div className="toast-title">{summary.title}</div>
        <div className="toast-detail" title={summary.detail}>{summary.detail}</div>
      </div>
      {summary.reveal && (
        <button
          className="toast-show"
          onClick={() => {
            void revealItemInDir(summary.reveal!);
            hide();
          }}
        >
          Show
        </button>
      )}
    </div>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Toast />
  </StrictMode>,
);
