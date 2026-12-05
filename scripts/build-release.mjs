#!/usr/bin/env node
// Local release build (npm run release). Rewrites your home folder and the
// repo path in the compiled binary, so the .dmg you share doesn't contain
// your username or folder layout.
import { spawnSync } from "node:child_process";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const flags = [`--remap-path-prefix=${root}=spinvert`, `--remap-path-prefix=${homedir()}=~`];
const env = { ...process.env, RUSTFLAGS: [process.env.RUSTFLAGS, ...flags].filter(Boolean).join(" ") };
const r = spawnSync("npx", ["tauri", "build", ...process.argv.slice(2)], { stdio: "inherit", env, cwd: root, shell: process.platform === "win32" });
process.exit(r.status ?? 1);
