import { describe, expect, it } from "vitest";
import { RingNavigator } from "./navigator";
import { CENTER, HOVER_GRACE_MS, LABEL_RADIUS, sliceAngle, type RingView } from "./rings";

const point = (view: RingView, index: number, r = LABEL_RADIUS): [number, number] => {
  const a = sliceAngle(view, index);
  return [CENTER + Math.cos(a) * r, CENTER + Math.sin(a) * r];
};
const indexOf = (view: RingView, id: string) => view.ring.items.findIndex((i) => i.id === id);

describe("RingNavigator", () => {
  it("opens a sub-ring when entering a nav slice, with the cursor resting on Back", () => {
    const nav = new RingNavigator();
    const lobby = nav.snapshot().view;
    expect(nav.move(...point(lobby, 0), 0)).toBe(true); // enter Photo
    const snap = nav.snapshot();
    expect(snap.view.ring.id).toBe("photo");
    expect(snap.view.ring.items[snap.hovered!].back).toBe(true);
  });

  it("does not switch again while the cursor rests on the same spot", () => {
    const nav = new RingNavigator();
    const lobby = nav.snapshot().view;
    nav.move(...point(lobby, 0), 0);
    const before = nav.snapshot();
    expect(nav.move(...point(lobby, 0), 16)).toBe(false);
    expect(nav.snapshot()).toBe(before);
  });

  it("goes back after leaving Back and entering it again", () => {
    const nav = new RingNavigator();
    const lobby = nav.snapshot().view;
    nav.move(...point(lobby, 0), 0); // into Photo
    const photo = nav.snapshot().view;
    nav.move(...point(photo, indexOf(photo, "jpg")), 10); // hover JPG
    nav.move(...point(photo, indexOf(photo, "back")), 20); // re-enter Back
    const snap = nav.snapshot();
    expect(snap.view.ring.id).toBe("lobby");
    expect(snap.hovered).toBe(0); // resting on Photo, which must not reopen
    expect(nav.move(...point(lobby, 0), 30)).toBe(false);
  });

  it("nests and unwinds two levels", () => {
    const nav = new RingNavigator();
    nav.move(...point(nav.snapshot().view, 0), 0); // Photo
    const photo = nav.snapshot().view;
    nav.move(...point(photo, indexOf(photo, "photo-tools")), 10); // Tools
    const tools = nav.snapshot().view;
    expect(tools.ring.id).toBe("photo-tools");
    nav.move(...point(tools, indexOf(tools, "upscale")), 20);
    nav.move(...point(tools, indexOf(tools, "back")), 30);
    expect(nav.snapshot().view.ring.id).toBe("photo");
    expect(nav.snapshot().view.start).toBeCloseTo(photo.start, 10);
  });

  it("resolves a drop on a target, and nothing on nav, back or the dead zone", () => {
    const nav = new RingNavigator();
    nav.move(...point(nav.snapshot().view, 0), 0);
    const photo = nav.snapshot().view;
    expect(nav.resolveDrop(...point(photo, indexOf(photo, "png")), 10)?.id).toBe("png");
    expect(nav.resolveDrop(...point(photo, indexOf(photo, "back")), 10)).toBeNull();
    expect(nav.resolveDrop(...point(photo, indexOf(photo, "photo-formats")), 10)).toBeNull();
  });

  it("uses the last hover within the grace period when the drop point hits nothing", () => {
    const nav = new RingNavigator();
    nav.move(...point(nav.snapshot().view, 0), 0);
    const photo = nav.snapshot().view;
    nav.move(...point(photo, indexOf(photo, "webp")), 100);
    nav.move(CENTER, CENTER, 120); // slipped into the dead zone
    expect(nav.resolveDrop(CENTER, CENTER, 100 + HOVER_GRACE_MS)?.id).toBe("webp");
    expect(nav.resolveDrop(CENTER, CENTER, 101 + HOVER_GRACE_MS)).toBeNull();
  });

  it("can start directly in a category ring with Back leading to the lobby", () => {
    const nav = new RingNavigator("music");
    const music = nav.snapshot().view;
    expect(music.ring.id).toBe("music");
    nav.move(...point(music, indexOf(music, "mp3")), 0);
    nav.move(...point(music, indexOf(music, "back")), 10);
    expect(nav.snapshot().view.ring.id).toBe("lobby");
  });

  it("opens the compress ring in place of the lobby", () => {
    const nav = new RingNavigator("compress");
    const view = nav.snapshot().view;
    expect(view.ring.id).toBe("compress");
    expect(nav.resolveDrop(...point(view, 1), 0)?.id).toBe("compress:balanced");
  });
});
