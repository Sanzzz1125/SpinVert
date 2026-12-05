// The ring layout lives in this ONE file: ring data + geometry + hit-testing,
// so what is drawn and what is hit can never drift apart.

import { arc } from "d3-shape";

// ---------------------------------------------------------------- geometry

export const WINDOW_SIZE = 320;
export const CENTER = WINDOW_SIZE / 2;
export const STAGE = 300;
export const CORE = 120;
/** The core shrinks to this scale while a drag is over the window. */
export const CORE_DRAG_SCALE = 0.86;
/** Inside this radius nothing is hit (the shrunken core). */
export const DEAD_ZONE = (CORE / 2) * CORE_DRAG_SCALE;
export const RING_INNER = DEAD_ZONE + 6;
export const RING_OUTER = 118;
/** Overshooting the ring a little still counts as aiming at that slice. */
export const HIT_OUTER = RING_OUTER + 22;
export const SEGMENT_GAP = 3;
export const CORNER_RADIUS = 7;
export const HOVER_POP = 5;
export const LABEL_RADIUS = (RING_INNER + RING_OUTER) / 2;
/** If a drop lands on nothing, use a slice hovered at most this long ago. */
export const HOVER_GRACE_MS = 150;

const TAU = Math.PI * 2;
/** Angles are screen angles: 0 = 3 o'clock, growing clockwise. Top = -PI/2. */
export const TOP = -Math.PI / 2;

// ---------------------------------------------------------------- data

export type RingId =
  | "lobby"
  | "photo"
  | "photo-formats"
  | "photo-tools"
  | "office"
  | "office-docs"
  | "office-data"
  | "video"
  | "video-tools"
  | "music"
  | "compress";

export type Category = "photo" | "office" | "video" | "music" | "compress";

/** Linux (Wayland) can't report a held Alt key, so the lobby gets a slice. */
const NO_MODIFIER_POLL = typeof navigator !== "undefined" && /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent);

export interface Item {
  /** Target id sent to Rust (e.g. "png", "remove-bg"), or a nav/back id. */
  id: string;
  /** "\n" splits the label over two lines (narrow side slices). */
  label: string;
  /** Small second line under the label. */
  sub?: string;
  disabled?: boolean;
  /** Entering this slice opens another ring. */
  nav?: RingId;
  /** Entering this slice returns to the previous ring. */
  back?: boolean;
  /** Colour family; defaults to the ring's. */
  category?: Category;
}

export interface Ring {
  id: RingId;
  /** Shown in the core while this ring is open. */
  name: string;
  items: Item[];
  category?: Category;
}

const BACK: Item = { id: "back", label: "‹ Back", back: true };
const t = (id: string, label = id.toUpperCase()): Item => ({ id, label });
const more = (label: string, nav: RingId, sub = "•••"): Item => ({ id: nav, label, sub, nav });

export const RINGS: Record<RingId, Ring> = {
  lobby: {
    id: "lobby",
    name: "Convert",
    items: [
      { id: "photo", label: "Photo", nav: "photo", category: "photo" },
      { id: "office", label: "Office", nav: "office", category: "office" },
      { id: "video", label: "Video", nav: "video", category: "video" },
      { id: "music", label: "Music", nav: "music", category: "music" },
      ...(NO_MODIFIER_POLL
        ? [{ id: "compress", label: "Compress", nav: "compress" as RingId, category: "compress" as Category }]
        : []),
    ],
  },
  photo: {
    id: "photo",
    name: "Photo",
    category: "photo",
    items: [
      t("jpg"),
      t("png"),
      t("webp"),
      t("heic"),
      t("pdf"),
      more("Formats", "photo-formats"),
      more("Tools", "photo-tools", "✦"),
      BACK,
    ],
  },
  "photo-formats": {
    id: "photo-formats",
    name: "Formats",
    category: "photo",
    items: [t("avif"), t("tiff"), t("gif"), t("bmp"), t("ico"), BACK],
  },
  "photo-tools": {
    id: "photo-tools",
    name: "Tools",
    category: "photo",
    items: [
      t("compress", "Compress"),
      t("remove-bg", "Remove\nBG"),
      t("upscale", "Upscale"),
      t("transform", "Transform"),
      t("square", "Square\n1:1"),
      t("clean-exif", "Clean\nEXIF"),
      BACK,
    ],
  },
  office: {
    id: "office",
    name: "Office",
    category: "office",
    items: [
      t("pdf"),
      t("docx", "WORD"),
      t("xlsx", "EXCEL"),
      t("csv"),
      more("Docs", "office-docs"),
      more("Data", "office-data"),
      BACK,
    ],
  },
  "office-docs": {
    id: "office-docs",
    name: "Docs",
    category: "office",
    items: [t("md"), t("txt"), t("html"), t("rtf"), t("epub"), t("odt"), BACK],
  },
  "office-data": {
    id: "office-data",
    name: "Data",
    category: "office",
    items: [t("json"), t("tsv"), t("yaml"), t("xml"), t("sql"), BACK],
  },
  video: {
    id: "video",
    name: "Video",
    category: "video",
    items: [
      t("mp4"),
      t("mov"),
      t("webm"),
      t("mkv"),
      t("gif"),
      more("Tools", "video-tools", "✦"),
      BACK,
    ],
  },
  "video-tools": {
    id: "video-tools",
    name: "Tools",
    category: "video",
    items: [
      t("compress", "Compress"),
      t("mute", "Mute"),
      t("extract-audio", "Extract\naudio"),
      t("1080p", "1080p"),
      t("720p", "720p"),
      BACK,
    ],
  },
  music: {
    id: "music",
    name: "Music",
    category: "music",
    items: [t("mp3"), t("wav"), t("m4a"), t("flac"), t("ogg"), BACK],
  },
  // Shown instead of the lobby while Option/Alt is held during a drag.
  compress: {
    id: "compress",
    name: "Compress",
    category: "compress",
    items: [
      { id: "compress:light", label: "Light" },
      { id: "compress:balanced", label: "Balanced" },
      { id: "compress:strong", label: "Strong" },
      { id: "compress:extreme", label: "Extreme" },
      { id: "compress:50", label: "50%" },
      { id: "compress:1080", label: "1080p" },
      { id: "compress:720", label: "720p" },
      { id: "compress:lossless", label: "Lossless" },
      ...(NO_MODIFIER_POLL ? [BACK] : []),
    ],
  },
};

// ---------------------------------------------------------------- views

/** A ring as placed on screen: `start` is the centre angle of slice 0. */
export interface RingView {
  ring: Ring;
  start: number;
}

export const sectorOf = (ring: Ring) => TAU / ring.items.length;

export const lobbyView = (): RingView => ({ ring: RINGS.lobby, start: TOP });

/** Centre angle of slice `index`. */
export const sliceAngle = (view: RingView, index: number) =>
  view.start + index * sectorOf(view.ring);

/**
 * Rotate a sub-ring so its Back slice sits exactly at `angle` (the centre of
 * the slice that opened it). Going back is then a small move.
 */
export function alignedSubRing(ring: Ring, angle: number): RingView {
  const back = ring.items.findIndex((i) => i.back);
  return { ring, start: back < 0 ? angle : angle - back * sectorOf(ring) };
}

// ---------------------------------------------------------------- hit test

/**
 * Slice index under the CSS point (x, y) in window coordinates, or null in the
 * dead zone or beyond the ring.
 */
export function hitTest(view: RingView, x: number, y: number): number | null {
  const dx = x - CENTER;
  const dy = y - CENTER;
  const dist = Math.hypot(dx, dy);
  if (dist < DEAD_ZONE || dist > HIT_OUTER) return null;
  const sector = sectorOf(view.ring);
  const from = view.start - sector / 2;
  const rel = (((Math.atan2(dy, dx) - from) % TAU) + TAU) % TAU;
  return Math.floor(rel / sector) % view.ring.items.length;
}

// ---------------------------------------------------------------- drawing

export interface SliceShape {
  /** SVG path, centred on (0, 0). */
  d: string;
  /** Label anchor relative to the centre. */
  labelX: number;
  labelY: number;
  /** Offset applied when the slice pops out on hover. */
  popX: number;
  popY: number;
}

const sliceArc = arc<null>()
  .innerRadius(RING_INNER)
  .outerRadius(RING_OUTER)
  .cornerRadius(CORNER_RADIUS)
  // padRadius * padAngle = constant linear gap between slices.
  .padRadius(100)
  .padAngle(SEGMENT_GAP / 100);

/** Pre-computes every slice path of a view once; hover never rebuilds them. */
export function sliceShapes(view: RingView): SliceShape[] {
  const sector = sectorOf(view.ring);
  return view.ring.items.map((_, i) => {
    const mid = sliceAngle(view, i);
    // d3 measures angles from 12 o'clock; ours from 3 o'clock.
    const d =
      sliceArc
        .startAngle(mid - sector / 2 + Math.PI / 2)
        .endAngle(mid + sector / 2 + Math.PI / 2)(null) ?? "";
    return {
      d,
      labelX: Math.cos(mid) * LABEL_RADIUS,
      labelY: Math.sin(mid) * LABEL_RADIUS,
      popX: Math.cos(mid) * HOVER_POP,
      popY: Math.sin(mid) * HOVER_POP,
    };
  });
}

/** A slice that is a real conversion target (not nav, back or disabled). */
export const isTarget = (item: Item | undefined): item is Item =>
  !!item && !item.nav && !item.back && !item.disabled;
