import { useEffect, useMemo, useRef, useState } from "react";
import { Ring } from "../rings/Ring";
import {
  DIRECT_MAX,
  DIRECT_MIN,
  PROFILES,
  RINGS,
  TOP,
  applyWorkshop,
  catalog,
  type Category,
  type WorkshopConfig,
} from "../rings/rings";
import { workshopGet, workshopSet } from "../shared/api";

const DEFAULT: WorkshopConfig = {
  direct: false,
  favourites: PROFILES.Designer,
  lobby: RINGS.lobby.items.map((i) => i.id),
  profile: "Designer",
};

const CATEGORY_NAMES: Record<Category, string> = {
  photo: "Photo",
  office: "Office",
  video: "Video",
  music: "Music",
  compress: "Compress",
};

const plain = (s: string) => s.replace("\n", " ");

/** Move `from` to `to` in a copy of `list`. */
function moved<T>(list: T[], from: number, to: number): T[] {
  const next = [...list];
  const [x] = next.splice(from, 1);
  next.splice(to, 0, x);
  return next;
}

export function Workshop() {
  const [config, setConfig] = useState<WorkshopConfig | null>(null);
  const entries = useMemo(catalog, []);
  const byKey = useMemo(() => new Map(entries.map((e) => [`${e.category}:${e.item.id}`, e])), [entries]);
  const dragFrom = useRef<{ list: "fav" | "lobby"; index: number } | null>(null);

  useEffect(() => {
    void workshopGet().then((c) => setConfig({ ...DEFAULT, ...((c as Partial<WorkshopConfig>) ?? {}) }));
  }, []);

  // Save shortly after each change; the circle re-applies it live.
  useEffect(() => {
    if (!config) return;
    const t = window.setTimeout(() => void workshopSet(config), 250);
    return () => window.clearTimeout(t);
  }, [config]);

  // The preview ring, rebuilt from the config being edited.
  const preview = useMemo(() => {
    applyWorkshop(config);
    return { ring: { ...RINGS.direct, items: [...RINGS.direct.items] }, start: TOP };
  }, [config]);

  if (!config) return null;
  const update = (patch: Partial<WorkshopConfig>) => setConfig({ ...config, ...patch });
  const toggleFavourite = (key: string) => {
    const has = config.favourites.includes(key);
    if (!has && config.favourites.length >= DIRECT_MAX) return;
    update({
      favourites: has ? config.favourites.filter((k) => k !== key) : [...config.favourites, key],
      profile: "Custom",
    });
  };

  const groups = (Object.keys(CATEGORY_NAMES) as Category[]).map((c) => ({
    category: c,
    items: entries.filter((e) => e.category === c),
  }));

  const dropOn = (list: "fav" | "lobby", index: number) => {
    const from = dragFrom.current;
    dragFrom.current = null;
    if (!from || from.list !== list || from.index === index) return;
    if (list === "fav") update({ favourites: moved(config.favourites, from.index, index), profile: "Custom" });
    else update({ lobby: moved(config.lobby, from.index, index) });
  };

  return (
    <div className="workshop">
      <header>
        <h1>Ring Workshop</h1>
        <p>Build a ring of your favourite formats and arrange the lobby. Changes apply right away.</p>
      </header>

      <section>
        <h2>Profile</h2>
        <div className="chips">
          {[...Object.keys(PROFILES), "Custom"].map((name) => (
            <button
              key={name}
              className={config.profile === name ? "chip on" : "chip"}
              onClick={() => (name === "Custom" ? update({ profile: name }) : update({ profile: name, favourites: PROFILES[name] }))}
            >
              {name}
            </button>
          ))}
        </div>
      </section>

      <section className="direct">
        <div className="direct-text">
          <h2>Direct Ring</h2>
          <label className="switch">
            <input type="checkbox" checked={config.direct} onChange={(e) => update({ direct: e.target.checked })} />
            <span>Open my favourites as soon as I drop files</span>
          </label>
          <p className="hint">
            {config.favourites.length} of {DIRECT_MAX} · at least {DIRECT_MIN}. Drag to reorder; “More” opens the full lobby.
          </p>
          <ol className="favourites">
            {config.favourites.map((key, i) => {
              const e = byKey.get(key);
              if (!e) return null;
              return (
                <li
                  key={key}
                  draggable
                  onDragStart={() => (dragFrom.current = { list: "fav", index: i })}
                  onDragOver={(ev) => ev.preventDefault()}
                  onDrop={() => dropOn("fav", i)}
                  className={`fav cat-${e.category}`}
                >
                  <span className="grip">⋮⋮</span>
                  {plain(e.item.label)}
                  <button aria-label="Remove" onClick={() => toggleFavourite(key)}>×</button>
                </li>
              );
            })}
          </ol>
        </div>
        <div className="preview" aria-hidden="true">
          <div className="stage">
            <Ring view={preview} hovered={null} />
            <div className="core dragging">
              <span className="core-title">Favourites</span>
            </div>
          </div>
        </div>
      </section>

      <section>
        <h2>Add favourites</h2>
        <div className="catalog">
          {groups.map((g) => (
            <div key={g.category} className="group">
              <h3>{CATEGORY_NAMES[g.category]}</h3>
              <div className="chips">
                {g.items.map((e) => {
                  const key = `${e.category}:${e.item.id}`;
                  const on = config.favourites.includes(key);
                  return (
                    <button
                      key={key}
                      className={`chip small cat-${e.category}${on ? " on" : ""}`}
                      title={`${e.ring}: ${plain(e.item.label)}`}
                      onClick={() => toggleFavourite(key)}
                    >
                      {plain(e.item.label)}
                    </button>
                  );
                })}
              </div>
            </div>
          ))}
        </div>
      </section>

      <section>
        <h2>Lobby order</h2>
        <ol className="lobby">
          {config.lobby.map((id, i) => {
            const item = RINGS.lobby.items.find((x) => x.id === id);
            if (!item) return null;
            return (
              <li
                key={id}
                draggable
                onDragStart={() => (dragFrom.current = { list: "lobby", index: i })}
                onDragOver={(ev) => ev.preventDefault()}
                onDrop={() => dropOn("lobby", i)}
                className={`fav cat-${item.category}`}
              >
                <span className="grip">⋮⋮</span>
                {item.label}
              </li>
            );
          })}
        </ol>
      </section>
    </div>
  );
}
