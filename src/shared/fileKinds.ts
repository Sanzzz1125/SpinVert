import type { Category } from "../rings/rings";

const KINDS: Record<Exclude<Category, "compress">, string[]> = {
  photo: [
    "jpg", "jpeg", "jfif", "png", "webp", "heic", "heif", "avif", "tif", "tiff", "gif",
    "bmp", "ico", "tga", "qoi", "psd", "svg", "dng", "cr2", "cr3", "nef", "arw",
  ],
  office: [
    "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp", "csv",
    "tsv", "json", "yaml", "yml", "xml", "sql", "md", "markdown", "txt", "html", "htm", "epub",
  ],
  video: ["mp4", "m4v", "mov", "webm", "mkv", "avi", "flv", "wmv", "mpg", "mpeg", "3gp", "ts"],
  music: ["mp3", "wav", "m4a", "aac", "flac", "ogg", "oga", "opus", "aiff", "aif", "wma", "caf"],
};

const BY_EXT = new Map<string, Category>(
  Object.entries(KINDS).flatMap(([kind, exts]) => exts.map((e) => [e, kind as Category])),
);

export const extOf = (path: string) => {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
};

/**
 * The single category every path belongs to, or null when they are mixed or
 * unknown. PDFs are deliberately ambiguous (photo pages or office document).
 */
export function commonKind(paths: string[]): Category | null {
  let kind: Category | null = null;
  for (const p of paths) {
    const k = BY_EXT.get(extOf(p));
    if (!k || (kind && k !== kind)) return null;
    kind = k;
  }
  return kind;
}
