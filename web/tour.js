import { agent, doing } from "./feed.js";

export const TOUR_STORE_KEY = "syslounge.toured";

export function shouldAutoStartTour(storage) {
  try {
    if (!storage || typeof storage.getItem !== "function") return false;
    return storage.getItem(TOUR_STORE_KEY) !== "1";
  } catch {
    return false;
  }
}

export function pickTourRobot(bots) {
  if (!Array.isArray(bots) || !bots.length) return null;
  return bots.find((b) => b.vis > 0.5 && b.s && !b.helper)
    || bots.find((b) => b.vis > 0.5 && !b.local)
    || bots.find((b) => b.vis > 0.5)
    || bots[0];
}

export function robotBadge(bot) {
  if (!bot) return "";
  if (bot.local) return "Local models · " + (bot.local.busy ? "GPU active" : "loaded");
  if (bot.s) return agent(bot.s) + " · " + doing(bot.a || bot.s);
  return agent({ key: bot.key }) + " · " + (bot.state === "open" ? "open" : "resting");
}

export function tourSteps(d, plan) {
  const totalGb = Math.max(1, Math.round((d?.machine?.memory_total || 0) / 2 ** 30));
  const unit = Math.max(1, 2 ** Math.ceil(Math.log2(totalGb / 128)));
  const storageX = plan?.front?.storageX ?? -5.2;
  const gpus = d?.gpus || [];
  const steps = [
    {
      id: "welcome",
      title: "Welcome to SysLounge",
      body: "Your machine as a live workshop. Every station lights up with real hardware load, colored by the coding agent driving it.",
      spot: [0, 1, 1.5, 3.5, 26, 31],
      overview: true
    },
    {
      id: "agents",
      title: "Meet your agents",
      body: "Each robot is an AI coding session—walking to the station that matches what it is doing and resting on the sofa when idle. Click any robot to inspect its live usage.",
      spot: [-6.5, 1.2, 4.2, 2.2, 10.5, 13.5],
      trackRobot: true
    },
    {
      id: "workshop",
      title: "The Workshop",
      body: "Watch where robots gather: the bookshelf for files, computers for shell commands, whiteboard for thinking, the rug when waiting on you, and the sofa while resting.",
      spot: [-4.8, 1.2, 3.6, 2.2, 11.5, 15.0]
    },
    {
      id: "processor",
      title: "Processor",
      body: "One blade per CPU thread. Lit bars rise with real-time load—colored by session or white for other apps—and glow warm when the processor heats up.",
      spot: [-8, 1.95, -3.5, 2, 8.2, 10.8]
    },
    {
      id: "memory",
      title: "Memory",
      body: `Each lit cell represents ${unit} GB of RAM (${totalGb} GB total). Colors show which agent holds memory so growth stands out at a glance.`,
      spot: [-0.52, 2.2, -4.4, 1.2, 7.8, 10.2]
    }
  ];
  if (gpus.length > 0) {
    steps.push({
      id: "graphics",
      title: "Graphics",
      body: `Your GPU${gpus.length > 1 ? "s" : ""} and VRAM usage. Shroud lights and fans scale with load, and local models appear here when loaded.`,
      spot: [8.4, 1.1, 4.0, 2, 6.2, 10.2]
    });
  }
  steps.push(
    {
      id: "internet",
      title: "Internet",
      body: "One fiber per active connection. Pulses travel between the switches and desks whenever agents search the web, read docs, or call APIs.",
      spot: [7.0, 1.85, -2.65, 2, 9.2, 14.5]
    },
    {
      id: "storage",
      title: "Storage",
      body: "Live drive capacity and read/write throughput. Beads stream across the meters as agents read, search, or modify files.",
      spot: [storageX, 0.96, 8.85, 1.35, 9.6, 13.4]
    }
  );
  if (d?.battery != null) {
    steps.push({
      id: "battery",
      title: "Battery",
      body: "Your laptop's charge level, charging state, and power draw—highlighting which sessions are using the most energy.",
      spot: [plan?.front?.battery?.x ?? -0.5, 1.1, 9.1, 1.2, 6.8, 9.5]
    });
  }
  return steps;
}

export function createTour({ rig, bots, getData, plan, onStart, onEnd, storage = globalThis.localStorage }) {
  const $ = (s) => document.querySelector(s);
  const el = $("#tour");
  const stepEl = $("#tour-step");
  const badgeEl = $("#tour-badge");
  const titleEl = $("#tour-title");
  const bodyEl = $("#tour-body");
  const dotsEl = $("#tour-dots");
  const prevBtn = $("#tour-prev");
  const nextBtn = $("#tour-next");
  const skipBtn = $("#tour-skip");
  const closeBtn = $("#tour-close");
  const whatBtn = $("#what");

  let open = false, index = 0, steps = [];

  function markSeen() {
    try { storage?.setItem?.(TOUR_STORE_KEY, "1"); } catch {}
  }

  function renderDots() {
    dotsEl.replaceChildren(...steps.map((s, i) => {
      const b = document.createElement("button");
      b.type = "button";
      b.setAttribute("role", "tab");
      b.setAttribute("aria-label", s.title);
      b.setAttribute("aria-selected", String(i === index));
      b.onclick = () => show(i);
      return b;
    }));
  }

  function show(i) {
    if (!steps.length) return;
    index = Math.max(0, Math.min(steps.length - 1, i));
    const step = steps[index];
    stepEl.textContent = `Step ${index + 1} of ${steps.length}`;
    titleEl.textContent = step.title;
    bodyEl.textContent = step.body;
    renderDots();
    prevBtn.hidden = index === 0;
    nextBtn.textContent = index === steps.length - 1 ? "Done" : "Next";
    if (step.trackRobot) {
      const bot = pickTourRobot(bots);
      const badge = robotBadge(bot);
      badgeEl.textContent = badge;
      badgeEl.hidden = !badge;
      rig.tourTo(step.spot, bot, { overview: false });
    } else {
      badgeEl.hidden = true;
      rig.tourTo(step.spot, null, { overview: !!step.overview });
    }
  }

  function start(at = 0) {
    steps = tourSteps(getData(), plan);
    onStart?.();
    open = true;
    markSeen();
    el.hidden = false;
    whatBtn?.setAttribute("aria-pressed", "true");
    show(at);
  }

  function end(restoreView = true) {
    if (!open) return;
    open = false;
    el.hidden = true;
    whatBtn?.setAttribute("aria-pressed", "false");
    markSeen();
    onEnd?.();
    rig.stop();
    if (restoreView) rig.reset();
  }

  function toggle() {
    if (open) end(true);
    else start(0);
  }

  prevBtn.onclick = () => show(index - 1);
  nextBtn.onclick = () => (index >= steps.length - 1 ? end(true) : show(index + 1));
  skipBtn.onclick = () => end(true);
  closeBtn.onclick = () => end(true);

  addEventListener("keydown", (e) => {
    if (!open) return;
    const tag = e.target?.tagName;
    if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") return;
    if (e.key === "ArrowRight") {
      e.preventDefault();
      index >= steps.length - 1 ? end(true) : show(index + 1);
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      if (index > 0) show(index - 1);
    } else if (e.key === "Enter" && tag !== "BUTTON" && tag !== "A") {
      e.preventDefault();
      index >= steps.length - 1 ? end(true) : show(index + 1);
    }
  });

  return { start, end, toggle, active: () => open };
}
