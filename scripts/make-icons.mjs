#!/usr/bin/env node
// Draws Spinvert's "Orbit" mark: the glass core with a comet racing around it.
//   node scripts/make-icons.mjs   -> assets/icon.svg (app) + assets/tray.svg (menu bar)
// Then: npx tauri icon assets/icon.svg  and  npx tauri icon assets/tray.svg -o <tmp> -p 64
import { writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const out = join(dirname(fileURLToPath(import.meta.url)), "..", "assets");
const rad = (d) => (d * Math.PI) / 180;
const pt = (cx, cy, r, a) => [cx + r * Math.cos(rad(a)), cy + r * Math.sin(rad(a))];
const f = ([x, y]) => `${x.toFixed(1)} ${y.toFixed(1)}`;

/** Comet: a ring segment that thickens from a fine tail to a round head. */
function comet(cx, cy, { r, from, to, thin, thick, head }) {
  const n = 96;
  const outer = [];
  const inner = [];
  for (let i = 0; i <= n; i++) {
    const t = i / n;
    const a = from + (to - from) * t;
    const w = thin + (thick - thin) * t ** 1.6;
    outer.push(pt(cx, cy, r + w / 2, a));
    inner.push(pt(cx, cy, r - w / 2, a));
  }
  const body = `M${outer.map(f).join(" L")} L${inner.reverse().map(f).join(" L")} Z`;
  const [hx, hy] = pt(cx, cy, r, to);
  return { body, hx, hy, headR: head };
}

const C = 512;
const orbit = { r: 360, from: -215, to: 55, thin: 26, thick: 118, head: 82 };

// ---- menu bar template (black on transparent; macOS tints it)
{
  const c = comet(C, C, orbit);
  writeFileSync(
    join(out, "tray.svg"),
    `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <path d="${c.body}" fill="#000"/>
  <circle cx="${c.hx.toFixed(1)}" cy="${c.hy.toFixed(1)}" r="${c.headR}" fill="#000"/>
  <circle cx="${C}" cy="${C}" r="150" fill="#000"/>
</svg>
`,
  );
}

// ---- app icon: dark squircle, glass core, comet in the four category colours
{
  const c = comet(C, C, { ...orbit, r: 300, thin: 18, thick: 96, head: 66 });
  writeFileSync(
    join(out, "icon.svg"),
    `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0.35" y2="1">
      <stop offset="0" stop-color="#262a63"/><stop offset="1" stop-color="#0b0c22"/>
    </linearGradient>
    <linearGradient id="trail" gradientUnits="userSpaceOnUse" x1="${C - 300}" y1="${C + 200}" x2="${C + 300}" y2="${C - 100}">
      <stop offset="0" stop-color="#3ddc97" stop-opacity="0.25"/>
      <stop offset="0.35" stop-color="#4d8bff"/>
      <stop offset="0.7" stop-color="#ff5c7a"/>
      <stop offset="1" stop-color="#ff9f43"/>
    </linearGradient>
    <radialGradient id="core" cx="0.35" cy="0.28" r="0.85">
      <stop offset="0" stop-color="#ffffff"/><stop offset="0.55" stop-color="#e6e8ff" stop-opacity="0.92"/><stop offset="1" stop-color="#9aa0ea" stop-opacity="0.8"/>
    </radialGradient>
    <radialGradient id="glow" cx="0.5" cy="0.5" r="0.5">
      <stop offset="0" stop-color="#ff9f43" stop-opacity="0.9"/><stop offset="1" stop-color="#ff9f43" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect x="100" y="100" width="824" height="824" rx="186" fill="url(#bg)"/>
  <path d="${c.body}" fill="url(#trail)"/>
  <circle cx="${c.hx.toFixed(1)}" cy="${c.hy.toFixed(1)}" r="${c.headR * 2.1}" fill="url(#glow)"/>
  <circle cx="${c.hx.toFixed(1)}" cy="${c.hy.toFixed(1)}" r="${c.headR}" fill="#ffb366"/>
  <circle cx="${C}" cy="${C}" r="150" fill="url(#core)"/>
  <circle cx="${C}" cy="${C}" r="149" fill="none" stroke="#fff" stroke-opacity="0.75" stroke-width="4"/>
</svg>
`,
  );
}
console.log("wrote assets/icon.svg and assets/tray.svg");
