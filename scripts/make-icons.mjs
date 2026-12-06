#!/usr/bin/env node
// Spinvert's icon is the app itself: the glass core inside its ring of
// slices, with the slice you're aiming at lit in orange.
//   node scripts/make-icons.mjs  -> assets/icon.svg (app) + assets/tray.svg (menu bar)
// Then: npx tauri icon assets/icon.svg
//       npx tauri icon assets/tray.svg -o <tmp> -p 64  (copy 64x64.png to src-tauri/icons/tray.png)
import { writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const out = join(dirname(fileURLToPath(import.meta.url)), "..", "assets");
const rad = (d) => (d * Math.PI) / 180;
const P = (r, a, dx = 0, dy = 0) => [512 + dx + r * Math.cos(rad(a)), 512 + dy + r * Math.sin(rad(a))];
const f = ([x, y]) => `${x.toFixed(1)} ${y.toFixed(1)}`;
const GAP = 10;

/** Ring slice i (0 = top, clockwise), optionally popped out like a hovered slice. */
function slice(i, ri, ro, pop = 0) {
  const a0 = -135 + i * 90 + GAP / 2;
  const a1 = a0 + 90 - GAP;
  const m = rad((a0 + a1) / 2);
  const dx = pop * Math.cos(m);
  const dy = pop * Math.sin(m);
  return `M${f(P(ro, a0, dx, dy))} A${ro} ${ro} 0 0 1 ${f(P(ro, a1, dx, dy))} L${f(P(ri, a1, dx, dy))} A${ri} ${ri} 0 0 0 ${f(P(ri, a0, dx, dy))} Z`;
}
const round = `stroke-linejoin="round"`;

writeFileSync(
  join(out, "icon.svg"),
  `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2c2c33"/><stop offset="1" stop-color="#111114"/></linearGradient>
    <linearGradient id="lit" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ffb14a"/><stop offset="1" stop-color="#ff7a2f"/></linearGradient>
    <radialGradient id="core" cx="0.38" cy="0.3" r="0.8"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#d9dbe8"/></radialGradient>
    <filter id="sh" x="-30%" y="-30%" width="160%" height="160%"><feDropShadow dx="0" dy="10" stdDeviation="14" flood-color="#000" flood-opacity="0.28"/></filter>
  </defs>
  <rect x="100" y="100" width="824" height="824" rx="185" fill="url(#bg)"/>
  <rect x="101" y="101" width="822" height="822" rx="184" fill="none" stroke="#fff" stroke-opacity="0.08" stroke-width="2"/>
  <g filter="url(#sh)">
    ${[0, 2, 3].map((i) => `<path d="${slice(i, 228, 330)}" fill="#fff" fill-opacity="0.2" stroke="#fff" stroke-opacity="0.2" stroke-width="22" ${round}/>`).join("\n    ")}
    <path d="${slice(1, 228, 330, 26)}" fill="url(#lit)" stroke="url(#lit)" stroke-width="22" ${round}/>
    <circle cx="512" cy="512" r="168" fill="url(#core)"/>
    <circle cx="512" cy="512" r="167" fill="none" stroke="#fff" stroke-width="3"/>
  </g>
</svg>
`,
);

// Menu bar: same shape as a template (macOS tints it for light/dark).
writeFileSync(
  join(out, "tray.svg"),
  `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  ${[0, 2, 3].map((i) => `<path d="${slice(i, 300, 470)}" fill="#000" stroke="#000" stroke-width="30" ${round} opacity="0.55"/>`).join("\n  ")}
  <path d="${slice(1, 300, 470, 34)}" fill="#000" stroke="#000" stroke-width="30" ${round}/>
  <circle cx="512" cy="512" r="220" fill="#000"/>
</svg>
`,
);
console.log("wrote assets/icon.svg and assets/tray.svg");
