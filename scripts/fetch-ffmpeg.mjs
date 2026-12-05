#!/usr/bin/env node
// Downloads a static ffmpeg build into src-tauri/binaries/ as a Tauri sidecar
// (ffmpeg-<target-triple>[.exe]), verifying its SHA-256.
//   node scripts/fetch-ffmpeg.mjs [target-triple]
// Builds: github.com/eugeneware/ffmpeg-static (GPL, shipped as a separate
// executable; licence and source link in THIRD-PARTY-NOTICES.md).
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const RELEASE = "b6.1.1";
// target triple -> [asset name, sha256 of the .gz]
const ASSETS = {
  "aarch64-apple-darwin": ["ffmpeg-darwin-arm64", "8923876afa8db5585022d7860ec7e589af192f441c56793971276d450ed3bbfa"],
  "x86_64-apple-darwin": ["ffmpeg-darwin-x64", "929b375c1182d956c51f7ac25e0b2b0411fb01f6f407aa15c9758efeb4242106"],
  "x86_64-pc-windows-msvc": ["ffmpeg-win32-x64", "8883a3dffbd0a16cf4ef95206ea05283f78908dbfb118f73c83f4951dcc06d77"],
  "x86_64-unknown-linux-gnu": ["ffmpeg-linux-x64", "bfe8a8fc511530457b528c48d77b5737527b504a3797a9bc4866aeca69c2dffa"],
  "aarch64-unknown-linux-gnu": ["ffmpeg-linux-arm64", "754a678672298bc68156adff58aa7385a592c2b30b1d0ae8750c45c915c4bac0"],
};

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = join(root, "src-tauri", "binaries");

function hostTriple() {
  try {
    const out = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
    return out.match(/^host: (.+)$/m)[1].trim();
  } catch {
    const key = `${process.platform}-${process.arch}`;
    return {
      "darwin-arm64": "aarch64-apple-darwin",
      "darwin-x64": "x86_64-apple-darwin",
      "win32-x64": "x86_64-pc-windows-msvc",
      "linux-x64": "x86_64-unknown-linux-gnu",
      "linux-arm64": "aarch64-unknown-linux-gnu",
    }[key];
  }
}

const triple = process.argv[2] ?? hostTriple();
const entry = ASSETS[triple];
if (!entry) throw new Error(`no ffmpeg build for ${triple}`);
const [asset, pinned] = entry;
const exe = triple.includes("windows") ? ".exe" : "";
const out = join(outDir, `ffmpeg-${triple}${exe}`);
const stamp = join(outDir, `.ffmpeg-${triple}`);

if (existsSync(out) && existsSync(stamp) && readFileSync(stamp, "utf8") === RELEASE) {
  console.log(`ffmpeg ${RELEASE} (${triple}) already present`);
  process.exit(0);
}

const url = `https://github.com/eugeneware/ffmpeg-static/releases/download/${RELEASE}/${asset}.gz`;
console.log(`fetching ${url}`);
const res = await fetch(url);
if (!res.ok) throw new Error(`download failed: HTTP ${res.status}`);
const gz = Buffer.from(await res.arrayBuffer());
const sha = createHash("sha256").update(gz).digest("hex");
if (pinned && pinned !== sha) throw new Error(`SHA-256 mismatch for ${asset}: got ${sha}, want ${pinned}`);
if (!pinned) console.warn(`warning: no pinned hash for ${asset}; got ${sha}`);

mkdirSync(outDir, { recursive: true });
writeFileSync(out, gunzipSync(gz));
chmodSync(out, 0o755);
writeFileSync(stamp, RELEASE);
console.log(`ffmpeg ${RELEASE} (${triple}) -> ${out}`);
