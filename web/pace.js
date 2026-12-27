// How many screen refreshes one drawn frame lasts. Whole numbers only: 60 of 144
// would last two and three by turns, which looks choppy. Calm targets ~24 fps
// with whole refresh strides (20 at 60 Hz, 24 at 120/144 Hz, 23.6 at 165 Hz).
export const LIVELY_HOLD_MS = 1000;

export const evenly = (ms, lively = true) => {
  if (!(ms > 0)) return 1;
  return lively
    ? Math.max(1, Math.floor(1000 / 59 / ms))
    : Math.max(1, Math.round(1000 / 23 / ms));
};

// Lively while anything is active, and for one second after the last activity.
export const isLively = (active, now, lastActive) =>
  Boolean(active) || (lastActive != null && now - lastActive < LIVELY_HOLD_MS);

// Pure stride decision for one screen refresh: 1 when an immediate event
// (resize, a new reading, or a click) must be shown at once.
export const pace = ({ gapMs, active, now, lastActive, immediate = false }) =>
  immediate ? 1 : evenly(gapMs, isLively(active, now, lastActive));

// A browser that is too busy to refresh at the screen's own speed looks like a
// slow screen, on which every refresh would be drawn, and that keeps it busy.
// So calm frames are also this far apart, whatever the refreshes look like.
export const CALM_GAP_MS = 35;

export const tooSoon = ({ active, now, lastActive, drawn, immediate = false }) =>
  !immediate && !isLively(active, now, lastActive) && now - drawn < CALM_GAP_MS;
