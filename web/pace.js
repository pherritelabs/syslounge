// Keep fractional refresh time across frames (e.g. 60 fps on a 144 Hz panel).
// New readings and clicks bypass the clock, and late frames never build a queue.
export const isLively = (active, now, lastActive) =>
  Boolean(active) || (lastActive != null && now - lastActive < 1000);

export function frameClock() {
  let next = 0, previous;
  return (now, lively, immediate = false) => {
    const step = 1000 / (lively ? 60 : 15);
    const reset = immediate || previous !== lively || now - next >= step;
    if (!reset && now + 1 < next) return false;
    next = (reset ? now : next) + step;
    previous = lively;
    return true;
  };
}

// Measure drawn frames, not refresh callbacks. Lower resolution only after
// sustained pressure, then restore full detail once movement stops.
export function resolution(native) {
  let since, frames = 0, scale = 1;
  return (now, lively) => {
    if (!lively || since == null || now - since > 2000) {
      since = now;
      frames = 0;
      scale = 1;
    } else {
      frames++;
      if (now - since < 1000) return native * scale;
      if (frames * 1000 / (now - since) < 50) scale = Math.max(.75, scale - .125);
      since = now;
      frames = 0;
    }
    return native * scale;
  };
}
