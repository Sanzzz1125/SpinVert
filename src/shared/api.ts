// Typed wrappers for the Rust commands.
import { Channel, invoke } from "@tauri-apps/api/core";

export interface Progress {
  done: number;
  total: number;
  unit: "file" | "page" | "percent";
}

export interface BatchResult {
  outputs: string[];
  errors: { path: string; message: string }[];
  pages: number;
  bytesBefore: number;
  bytesAfter: number;
  note: string | null;
}

export function convertBatch(
  paths: string[],
  format: string,
  onProgress: (p: Progress) => void,
): Promise<BatchResult> {
  const channel = new Channel<Progress>();
  channel.onmessage = onProgress;
  return invoke<BatchResult>("convert_batch", { paths, format, onProgress: channel });
}

const UNITS = ["B", "KB", "MB", "GB"];
export function formatBytes(n: number): string {
  let i = 0;
  while (n >= 1000 && i < UNITS.length - 1) {
    n /= 1000;
    i++;
  }
  return `${n >= 100 || i === 0 ? Math.round(n) : n.toFixed(1)} ${UNITS[i]}`;
}

export interface Estimate {
  token: number;
  level: string;
  bytes: number | null;
  bytesBefore: number;
}

/** Streams one estimate per compress level; stale tokens are cancelled in Rust. */
export function compressEstimate(paths: string[], token: number, onEstimate: (e: Estimate) => void) {
  const channel = new Channel<Estimate>();
  channel.onmessage = onEstimate;
  return invoke<void>("compress_estimate", { paths, token, onEstimate: channel });
}

export const optionKeyDown = () => invoke<boolean>("option_key_down").catch(() => false);
