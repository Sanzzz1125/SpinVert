// Drives the ring while a drag is over the window. Pure logic, no DOM, so it
// is unit-tested. Rings switch only when the cursor ENTERS a nav/back slice,
// never while it rests on one.

import {
  HOVER_GRACE_MS,
  RINGS,
  alignedSubRing,
  hitTest,
  isTarget,
  lobbyView,
  sliceAngle,
  type Item,
  type RingId,
  type RingView,
} from "./rings";

export interface NavSnapshot {
  view: RingView;
  /** Index of the slice under the cursor, or null. */
  hovered: number | null;
}

interface Frame {
  view: RingView;
  /** Slice in the PARENT frame that opened this one. */
  openedFrom: number | null;
}

export class RingNavigator {
  private stack: Frame[] = [{ view: lobbyView(), openedFrom: null }];
  private hovered: number | null = null;
  private lastHit: { index: number; at: number } | null = null;
  private snap: NavSnapshot;

  constructor(start: RingId = "lobby") {
    if (start === "direct") {
      this.stack = [{ view: { ring: RINGS.direct, start: lobbyView().start }, openedFrom: null }];
    } else if (start === "compress" && !lobbyView().ring.items.some((i) => i.nav === "compress")) {
      // The Alt ring replaces the lobby outright.
      this.stack = [{ view: { ring: RINGS.compress, start: lobbyView().start }, openedFrom: null }];
    } else if (start !== "lobby") {
      // Open straight into a category, as if entered from its lobby slice.
      const lobby = this.stack[0].view;
      const from = lobby.ring.items.findIndex((i) => i.nav === start);
      if (from >= 0) this.push(RINGS[start], from);
    }
    this.snap = this.makeSnapshot();
  }

  /** Stable object: changes identity only when the picture changes. */
  snapshot(): NavSnapshot {
    return this.snap;
  }

  /**
   * Feed a cursor position (CSS px, window coordinates). Returns true when the
   * visible state changed, so callers re-render only then.
   */
  move(x: number, y: number, now: number): boolean {
    const index = hitTest(this.top.view, x, y);
    if (index !== null) this.lastHit = { index, at: now };
    if (index === this.hovered) return false;

    const item = index === null ? undefined : this.top.view.ring.items[index];
    if (item?.back && this.stack.length > 1) {
      const closed = this.stack.pop()!;
      // The cursor now rests on the slice that opened the ring we left.
      this.setHovered(closed.openedFrom, now);
    } else if (item?.nav === "lobby") {
      // "More" on the Direct Ring: swap to the full lobby.
      this.stack = [{ view: lobbyView(), openedFrom: null }];
      this.setHovered(null, now);
    } else if (item?.nav) {
      this.push(RINGS[item.nav], index!);
      // The cursor now rests on the new ring's Back slice; that must not
      // count as entering it.
      const back = this.top.view.ring.items.findIndex((i) => i.back);
      this.setHovered(back >= 0 ? back : null, now);
    } else {
      this.hovered = index;
    }
    this.snap = this.makeSnapshot();
    return true;
  }

  /**
   * The target to run for a drop at (x, y): the slice under the point, or the
   * slice hovered within the grace period if the point hits nothing.
   */
  resolveDrop(x: number, y: number, now: number): Item | null {
    let index = hitTest(this.top.view, x, y);
    if (index === null && this.lastHit && now - this.lastHit.at <= HOVER_GRACE_MS) {
      index = this.lastHit.index;
    }
    const item = index === null ? undefined : this.top.view.ring.items[index];
    return isTarget(item) ? item : null;
  }

  private get top(): Frame {
    return this.stack[this.stack.length - 1];
  }

  private push(ring: (typeof RINGS)[RingId], from: number) {
    const angle = sliceAngle(this.top.view, from);
    this.stack.push({ view: alignedSubRing(ring, angle), openedFrom: from });
  }

  private setHovered(index: number | null, now: number) {
    this.hovered = index;
    this.lastHit = index === null ? null : { index, at: now };
  }

  private makeSnapshot(): NavSnapshot {
    return { view: this.top.view, hovered: this.hovered };
  }
}
