import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { Workshop } from "./Workshop";
import "../app/app.css";
import "../rings/ring.css";
import "./workshop.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Workshop />
  </StrictMode>,
);
