#!/usr/bin/env node
// Downloads the PDFium shared library that pdfium-render expects into
// src-tauri/resources/pdfium/, verifying its SHA-256 when one is pinned.
//   node scripts/fetch-pdfium.mjs [platform]   e.g. mac-arm64, win-x64, linux-x64
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, copyFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

// Must match the pdfium_* feature pdfium-render is built with (pdfium_latest).
const BUILD = "8125";
// SHA-256 of each archive. Fill in new platforms the first time they are fetched.
const PINNED = {
  "mac-arm64": "4939bd935ac83ddc09a3a4f038bc43a19cea1660316a3667f26cb07a070e139d",
  "mac-x64": "8a5193535b80c7215d8932f6647ae5097465b6dba2811602c21e120c2af112b0",
  "win-x64": "9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b",
  "win-arm64": "d394ba61991fb53f4d87f70988035f337d9e73f2bd2c3c1b966df8c43fcabb05",
  "linux-x64": "e1c3ce6e270cb5e0c20816b379ad9f2c1309972697c505f508de92bf5e7d6659",
  "linux-arm64": "8b8818f2ec57d1b213d952ca6d7f0ffeca9d0110487d0e20ad83ba918bc92efa",
};
const LIB = { mac: "lib/libpdfium.dylib", win: "bin/pdfium.dll", linux: "lib/libpdfium.so" };

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = join(root, "src-tauri", "resources", "pdfium");

function hostPlatform() {
  const os = { darwin: "mac", win32: "win", linux: "linux" }[process.platform];
  const arch = { arm64: "arm64", x64: "x64" }[process.arch];
  if (!os || !arch) throw new Error(`unsupported host ${process.platform}-${process.arch}`);
  return `${os}-${arch}`;
}

const platform = process.argv[2] ?? hostPlatform();
const os = platform.split("-")[0];
const libRel = LIB[os];
const outLib = join(outDir, libRel.split("/").pop());
const stamp = join(outDir, ".build");

if (existsSync(outLib) && existsSync(stamp) && readFileSync(stamp, "utf8") === `${BUILD} ${platform}`) {
  console.log(`pdfium ${BUILD} (${platform}) already present`);
  process.exit(0);
}

const url = `https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F${BUILD}/pdfium-${platform}.tgz`;
console.log(`fetching ${url}`);
const res = await fetch(url);
if (!res.ok) throw new Error(`download failed: HTTP ${res.status}`);
const archive = Buffer.from(await res.arrayBuffer());
const sha = createHash("sha256").update(archive).digest("hex");
const pinned = PINNED[platform];
if (pinned && pinned !== sha) throw new Error(`SHA-256 mismatch for ${platform}: got ${sha}, want ${pinned}`);
if (!pinned) console.warn(`warning: no pinned hash for ${platform}; got ${sha} (pin it in scripts/fetch-pdfium.mjs)`);

const work = mkdtempSync(join(tmpdir(), "pdfium-"));
try {
  const tgz = join(work, "pdfium.tgz");
  writeFileSync(tgz, archive);
  execFileSync("tar", ["-xzf", tgz, "-C", work, libRel]);
  mkdirSync(outDir, { recursive: true });
  copyFileSync(join(work, libRel), outLib);
  for (const lic of ["LICENSE"]) {
    try {
      execFileSync("tar", ["-xzf", tgz, "-C", work, lic]);
      copyFileSync(join(work, lic), join(outDir, "PDFIUM-LICENSE.txt"));
    } catch {
      /* licence file layout differs between releases */
    }
  }
  writeFileSync(stamp, `${BUILD} ${platform}`);
  console.log(`pdfium ${BUILD} (${platform}) -> ${outLib}`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
