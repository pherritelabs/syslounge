// Pure style and theme definitions for Wave 1 room customization.
// No DOM or Three.js dependencies so Node unit tests can cover validation.

export const STYLES = {
  mood: ["evening", "day", "night"],
  floor: ["oak", "walnut", "birch", "herringbone", "concrete"],
  lounge: ["petrol", "cognac", "midnight", "sage"],
  shelf: ["credenza", "library", "vinyl", "filing", "gallery"],
  desk: ["modern", "crt", "dual", "ultrawide", "mainframe"],
  cpu: ["blades", "glass", "copper", "deck", "obsidian"],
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
  lounge: "petrol",
  shelf: "credenza",
  desk: "modern",
  cpu: "blades"
};

const VISUAL_KEYS = ["mood", "floor", "lounge", "shelf", "desk", "cpu"];

export const THEMES = {
  workshop: {
    label: "Workshop",
    mood: "evening",
    floor: "oak",
    lounge: "petrol",
    shelf: "credenza",
    desk: "modern",
    cpu: "blades"
  },
  midnight: {
    label: "Midnight Studio",
    mood: "night",
    floor: "walnut",
    lounge: "midnight",
    shelf: "vinyl",
    desk: "dual",
    cpu: "obsidian"
  },
  retro: {
    label: "Retro Lab",
    mood: "evening",
    floor: "herringbone",
    lounge: "cognac",
    shelf: "filing",
    desk: "crt",
    cpu: "copper"
  },
  nordic: {
    label: "Nordic",
    mood: "day",
    floor: "birch",
    lounge: "sage",
    shelf: "gallery",
    desk: "ultrawide",
    cpu: "glass"
  }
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
