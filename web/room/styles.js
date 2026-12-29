// Pure style and theme definitions for room customization (Waves 1 & 2 + lounge/board polish).
// No DOM or Three.js dependencies so Node unit tests can cover validation.

export const STYLES = {
  mood: ["evening", "day", "night"],
  floor: ["oak", "walnut", "birch", "herringbone", "concrete"],
  stage: ["plinth", "faded"],
  lounge: ["petrol", "cognac", "midnight", "sage", "daybed"],
  rug: ["terracotta", "oatmeal", "midnight", "kilim", "checkered"],
  shelf: ["credenza", "library", "vinyl", "filing", "gallery"],
  board: ["flowchart", "chalk", "cork", "glass", "kanban", "pegboard"],
  desk: ["modern", "crt", "dual", "ultrawide", "mainframe"],
  cpu: ["blades", "glass", "copper", "deck", "obsidian"],
  ram: ["grid", "dimm", "core", "blocks"],
  net: ["switches", "patchbay", "glass", "dishes"],
  gpu: ["shroud", "industrial", "liquid", "blower"],
  battery: ["wall", "cylinder", "rugged", "bench"],
  motion: ["auto", "full", "calm"],
  pastime: ["mix", "coffee", "book", "quiet", "bare"]
};

export const DEFAULTS = {
  extras: true,
  pastime: "mix",
  mood: "evening",
  meters: true,
  motion: "auto",
  floor: "oak",
  stage: "plinth",
  lounge: "petrol",
  rug: "terracotta",
  shelf: "credenza",
  board: "flowchart",
  desk: "modern",
  cpu: "blades",
  ram: "grid",
  net: "switches",
  gpu: "shroud",
  battery: "wall"
};

const VISUAL_KEYS = ["mood", "floor", "lounge", "rug", "shelf", "board", "desk", "cpu", "ram", "net", "gpu", "battery"];

export const THEMES = {
  workshop: {
    label: "Workshop",
    mood: "evening",
    floor: "oak",
  stage: "plinth",
    lounge: "petrol",
    rug: "terracotta",
    shelf: "credenza",
    board: "flowchart",
    desk: "modern",
    cpu: "blades",
    ram: "grid",
    net: "switches",
    gpu: "shroud",
    battery: "wall"
  },
  midnight: {
    label: "Midnight Studio",
    mood: "night",
    floor: "walnut",
    lounge: "midnight",
    rug: "midnight",
    shelf: "vinyl",
    board: "kanban",
    desk: "dual",
    cpu: "obsidian",
    ram: "dimm",
    net: "dishes",
    gpu: "industrial",
    battery: "rugged"
  },
  retro: {
    label: "Retro Lab",
    mood: "evening",
    floor: "herringbone",
    lounge: "cognac",
    rug: "kilim",
    shelf: "filing",
    board: "cork",
    desk: "crt",
    cpu: "copper",
    ram: "core",
    net: "patchbay",
    gpu: "blower",
    battery: "bench"
  },
  nordic: {
    label: "Nordic",
    mood: "day",
    floor: "birch",
    lounge: "sage",
    rug: "oatmeal",
    shelf: "gallery",
    board: "glass",
    desk: "ultrawide",
    cpu: "glass",
    ram: "blocks",
    net: "glass",
    gpu: "liquid",
    battery: "cylinder"
  }
};

const RUG_BY_LOUNGE = {
  cognac: "oatmeal",
  sage: "oatmeal",
  midnight: "midnight"
};

export function resolvePreferences(saved) {
  const src = saved && typeof saved === "object" ? saved : {};
  const out = {
    extras: src.extras !== false,
    meters: src.meters !== false
  };
  for (const [key, allowed] of Object.entries(STYLES)) {
    out[key] = allowed.includes(src[key]) ? src[key] : DEFAULTS[key];
  }
  // Migrate Wave 1/2 saved preferences that did not store `rug` separately.
  if (!STYLES.rug.includes(src.rug) && Object.hasOwn(RUG_BY_LOUNGE, out.lounge)) {
    out.rug = RUG_BY_LOUNGE[out.lounge];
  }
  return out;
}

export function applyTheme(prefs, id) {
  const theme = Object.hasOwn(THEMES, id) ? THEMES[id] : null;
  if (!theme) return prefs;
  const next = { ...prefs };
  for (const key of VISUAL_KEYS) next[key] = theme[key];
  return next;
}

export function matchingTheme(prefs) {
  for (const [id, theme] of Object.entries(THEMES)) {
    if (VISUAL_KEYS.every((key) => prefs?.[key] === theme[key])) return id;
  }
  return null;
}
