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
  label: string,
  onProgress: (p: Progress) => void,
): Promise<BatchResult> {
  const channel = new Channel<Progress>();
  channel.onmessage = onProgress;
  return invoke<BatchResult>("convert_batch", { paths, format, label, onProgress: channel });
}

export interface ToastSummary {
  title: string;
  detail: string;
  reveal: string | null;
  ok: boolean;
}

export const showToast = (summary: ToastSummary) => invoke("show_toast", { summary }).catch(() => {});
export const pasteClipboard = () => invoke<string[]>("paste_clipboard");
export const openWorkshop = () => invoke("open_workshop").catch(() => {});
export const workshopGet = () => invoke<unknown>("workshop_get").catch(() => null);
export const workshopSet = (config: unknown) => invoke("workshop_set", { config });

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

export interface MissingModel {
  id: string;
  label: string;
  bytes: number;
}

export const missingModels = (format: string) =>
  invoke<MissingModel[]>("missing_models", { format }).catch(() => [] as MissingModel[]);

export function downloadModels(format: string, onProgress: (p: Progress) => void): Promise<void> {
  const channel = new Channel<Progress>();
  channel.onmessage = onProgress;
  return invoke<void>("download_models", { format, onProgress: channel });
}
