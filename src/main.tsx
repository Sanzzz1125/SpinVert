import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { App } from "./app/App";
import "./app/app.css";
import "./rings/ring.css";

// macOS gets real glass from a native view behind the webview. Assume it
// up front to avoid a flash of the CSS fallback, then confirm with Rust.
const root = document.documentElement;
if (navigator.userAgent.includes("Mac OS")) root.dataset.nativeGlass = "";
invoke<boolean>("native_glass")
  .then((ok) => {
    if (ok) root.dataset.nativeGlass = "";
    else delete root.dataset.nativeGlass;
  })
  .catch(() => delete root.dataset.nativeGlass);

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
