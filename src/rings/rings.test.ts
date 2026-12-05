import { describe, expect, it } from "vitest";
import {
  CENTER,
  DEAD_ZONE,
  HIT_OUTER,
  LABEL_RADIUS,
  RINGS,
  TOP,
  alignedSubRing,
  hitTest,
  lobbyView,
  sectorOf,
  sliceAngle,
  sliceShapes,
  type RingId,
} from "./rings";

const at = (angle: number, r = LABEL_RADIUS): [number, number] => [
  CENTER + Math.cos(angle) * r,
  CENTER + Math.sin(angle) * r,
];

describe("ring data", () => {
  it("every nav points at an existing ring and every sub-ring has one Back", () => {
    for (const ring of Object.values(RINGS)) {
      for (const item of ring.items) {
        if (item.nav) expect(RINGS[item.nav as RingId]).toBeDefined();
      }
      const backs = ring.items.filter((i) => i.back).length;
      expect(backs).toBe(["lobby", "compress", "direct"].includes(ring.id) ? 0 : 1);
    }
  });

  it("item ids are unique within a ring", () => {
    for (const ring of Object.values(RINGS)) {
      const ids = ring.items.map((i) => i.id);
      expect(new Set(ids).size).toBe(ids.length);
    }
  });
});

describe("hitTest", () => {
  const lobby = lobbyView();

  it("puts the first slice at the top and goes clockwise", () => {
    expect(hitTest(lobby, ...at(TOP))).toBe(0); // Photo, top
    expect(hitTest(lobby, ...at(0))).toBe(1); // Office, right
    expect(hitTest(lobby, ...at(Math.PI / 2))).toBe(2); // Video, bottom
    expect(hitTest(lobby, ...at(Math.PI))).toBe(3); // Music, left
  });

  it("ignores the dead zone and anything beyond the ring", () => {
    expect(hitTest(lobby, CENTER, CENTER)).toBeNull();
    expect(hitTest(lobby, ...at(TOP, DEAD_ZONE - 1))).toBeNull();
    expect(hitTest(lobby, ...at(TOP, HIT_OUTER + 1))).toBeNull();
    expect(hitTest(lobby, ...at(TOP, HIT_OUTER - 1))).toBe(0);
  });

  it("splits slices exactly at their borders", () => {
    const half = sectorOf(lobby.ring) / 2;
    expect(hitTest(lobby, ...at(TOP + half - 0.01))).toBe(0);
    expect(hitTest(lobby, ...at(TOP + half + 0.01))).toBe(1);
    expect(hitTest(lobby, ...at(TOP - half + 0.01))).toBe(0);
    expect(hitTest(lobby, ...at(TOP - half - 0.01))).toBe(3);
  });

  it("matches the drawn label position of every slice in every ring", () => {
    for (const ring of Object.values(RINGS)) {
      const view = alignedSubRing(ring, 1.234);
      sliceShapes(view).forEach((s, i) => {
        expect(hitTest(view, CENTER + s.labelX, CENTER + s.labelY)).toBe(i);
      });
    }
  });
});

describe("alignedSubRing", () => {
  it("puts Back exactly at the angle of the slice that opened the ring", () => {
    const lobby = lobbyView();
    for (const [i, item] of lobby.ring.items.entries()) {
      const angle = sliceAngle(lobby, i);
      const sub = alignedSubRing(RINGS[item.nav!], angle);
      const back = sub.ring.items.findIndex((x) => x.back);
      expect(sliceAngle(sub, back)).toBeCloseTo(angle, 10);
      expect(hitTest(sub, ...at(angle))).toBe(back);
    }
  });
});

describe("sliceShapes", () => {
  it("produces one closed path per slice", () => {
    const shapes = sliceShapes(lobbyView());
    expect(shapes).toHaveLength(4);
    for (const s of shapes) expect(s.d).toMatch(/^M.*Z$/);
  });
});

describe("workshop", () => {
  it("builds a Direct Ring from favourites and reorders the lobby", async () => {
    const { applyWorkshop, directRingEnabled, PROFILES } = await import("./rings");
    applyWorkshop({ direct: true, favourites: PROFILES.Designer, lobby: ["music", "video", "office", "photo"] });
    expect(directRingEnabled()).toBe(true);
    expect(RINGS.direct.items.length).toBe(PROFILES.Designer.length + 1);
    expect(RINGS.lobby.items[0].id).toBe("music");
    applyWorkshop(null);
    expect(directRingEnabled()).toBe(false);
    expect(RINGS.lobby.items[0].id).toBe("photo");
  });

  it("every profile favourite exists in the catalog", async () => {
    const { catalog, PROFILES } = await import("./rings");
    const keys = new Set(catalog().map((e) => `${e.category}:${e.item.id}`));
    for (const [name, favs] of Object.entries(PROFILES)) {
      for (const f of favs) expect(keys.has(f), `${name}: ${f}`).toBe(true);
    }
  });
});
