// The demo entry: the same room over made-up readings, with the old options.
import { boot } from "./boot.js";
import { snapshot } from "./dev/made-up.js";
import { shaper } from "./live.js";
import { summaryText } from "./feed.js";

const params = new URLSearchParams(location.search);
const opts = { ...Object.fromEntries(params), small: params.get("pc") === "small", servers: params.get("servers") === "1" };
const sh = shaper();
// The demo shows only what the program measures today. ?all=1 brings the rest.
const today = (d) => params.get("all") === "1" ? d : { ...d, disk: [], gpus: d.gpus.map((g) => ({ ...g, slowed: false })),
  battery: d.battery && { ...d.battery, by: [] } };
const reading = (second) => sh.shape(today(snapshot(second, opts)));

boot({
  label: "Demo",
  first: () => Promise.resolve(reading(0)),
  next: (second) => reading(Math.max(0, second)),
  status: () => "live",
  summary: (d) => summaryText(d, "live", "Demo")
});
