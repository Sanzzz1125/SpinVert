#!/usr/bin/env node
// Builds the app (same as `tauri build`) without local folder paths inside it.
import { spawnSync } from "node:child_process";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const flags = [`--remap-path-prefix=${root}=spinvert`, `--remap-path-prefix=${homedir()}=~`];
const env = { ...process.env, RUSTFLAGS: [process.env.RUSTFLAGS, ...flags].filter(Boolean).join(" ") };
// Same for the C/C++ libraries (speech engine, image codecs). Not for MSVC.
if (process.platform !== "win32") {
  const c = [`-ffile-prefix-map=${root}=spinvert`, `-ffile-prefix-map=${homedir()}=~`].join(" ");
  env.CFLAGS = [process.env.CFLAGS, c].filter(Boolean).join(" ");
  env.CXXFLAGS = [process.env.CXXFLAGS, c].filter(Boolean).join(" ");
}
const r = spawnSync("npx", ["tauri", "build", ...process.argv.slice(2)], { stdio: "inherit", env, cwd: root, shell: process.platform === "win32" });
process.exit(r.status ?? 1);
