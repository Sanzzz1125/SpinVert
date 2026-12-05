// Dev-only: renders ring states side by side to review the visuals in a
// normal browser. Open http://localhost:1420/src/debug/gallery.html
import { createRoot } from "react-dom/client";
import { Ring } from "../rings/Ring";
import { RingNavigator } from "../rings/navigator";
import { CENTER, LABEL_RADIUS, isTarget, sliceAngle } from "../rings/rings";
import type { RingId } from "../rings/rings";
import "../app/app.css";
import "../rings/ring.css";

/** Build a navigator state by "moving" through slice ids. */
function stateAfter(start: RingId, path: string[]) {
  const nav = new RingNavigator(start);
  let t = 0;
  for (const id of path) {
    const view = nav.snapshot().view;
    const i = view.ring.items.findIndex((x) => x.id === id);
    const a = sliceAngle(view, i);
    nav.move(CENTER + Math.cos(a) * LABEL_RADIUS, CENTER + Math.sin(a) * LABEL_RADIUS, (t += 50));
  }
  return nav.snapshot();
}

const cases: [string, ReturnType<typeof stateAfter> | null][] = [
  ["Idle", null],
  ["Lobby", stateAfter("lobby", [])],
    ["Photo ring, PNG", stateAfter("lobby", ["photo", "png"])],
  ["Photo tools", stateAfter("lobby", ["photo", "photo-tools", "square"])],
  ["Office (smart start)", stateAfter("office", ["docx"])],
  ["Video tools", stateAfter("video", ["video-tools", "extract-audio"])],
  ["Music", stateAfter("music", ["flac"])],
  ["⌥ Compress, Strong", stateAfter("compress", ["compress:strong"])],
];

const SUBS: Record<string, string> = {
  "compress:light": "2.9 MB",
  "compress:balanced": "1.6 MB",
  "compress:strong": "610 KB",
  "compress:extreme": "240 KB",
  "compress:50": "720 KB",
  "compress:1080": "980 KB",
  "compress:720": "450 KB",
  "compress:lossless": "3.9 MB",
};

function Tile({ title, snap }: { title: string; snap: ReturnType<typeof stateAfter> | null }) {
  const hovered = snap && snap.hovered !== null ? snap.view.ring.items[snap.hovered] : undefined;
  const compress = snap?.view.ring.id === "compress";
  const label = !snap
    ? "Drop"
    : compress && isTarget(hovered)
      ? SUBS[hovered.id]
      : isTarget(hovered)
        ? `→ ${hovered.label.replace("\n", " ")}`
        : snap.view.ring.name;
  return (
    <figure style={{ margin: 0 }}>
      <div className="stage" style={{ width: 320, height: 320 }}>
        {snap && <Ring view={snap.view} hovered={snap.hovered} subs={compress ? SUBS : undefined} />}
        <div className={snap ? "core dragging" : "core"}>
          <span className={label.length > 10 ? "core-title long" : "core-title"}>{label}</span>
          {snap && <span className="core-sub">{compress ? "−85% of 4.2 MB" : "3 files · hold ⌥"}</span>}
        </div>
      </div>
      {!HERO && (
        <figcaption style={{ font: "12px system-ui", textAlign: "center", opacity: 0.7 }}>{title}</figcaption>
      )}
    </figure>
  );
}

// ?hero renders the README image: four states, no captions.
const HERO = new URLSearchParams(location.search).has("hero");
const HERO_CASES = ["Lobby", "Photo ring, PNG", "⌥ Compress, Strong", "Video tools"];
const shown = HERO ? cases.filter(([t]) => HERO_CASES.includes(t)) : cases;

document.body.style.cssText = HERO
  ? "margin:0;padding:16px 10px;background:linear-gradient(120deg,#1d2b64 0%,#4b3c8f 45%,#c06c84 80%,#f8b195 100%);min-height:100vh"
  : "margin:0;padding:16px;background:linear-gradient(135deg,#7aa7d9,#c9a4d8 50%,#f3c69b);min-height:100vh";
createRoot(document.getElementById("root")!).render(
  <div style={{ display: "grid", gridTemplateColumns: "repeat(4, 320px)", gap: HERO ? 10 : 8 }}>
    {shown.map(([t, s]) => (
      <Tile key={t} title={t} snap={s} />
    ))}
  </div>,
);
