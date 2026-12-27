// Who is in the room. From the readings' agents and sessions it says which
// robots there are and what each is: one resident per agent, kept for as long
// as the page is open; a guest of the same kind for a session whose resident
// is busy. Pure: no DOM, no three.js, no clock of its own, time comes from the
// reading.
//
// A session leaves and comes back within ten seconds: the same robot takes it
// again, so a guest does not walk out and in over a hiccup. A robot never
// changes its session while it has one, and a free resident never swaps a
// guest back into its session.

const BACK_MS = 10000;  // a session that returns within this keeps its robot
const AWAY = 3;         // readings without an agent before its resident leaves

export function residents() {
  const people = [];                  // residents, in the order they walked in
  const byAgent = new Map();          // agent -> resident
  const guests = [];                  // guests, in the order they walked in
  const back = new Map();             // session key -> { key, at } of the robot it had
  let seq = 0;

  const agentOf = (key) => key.split(":")[0];
  const find = (key) => byAgent.get(key) || guests.find((g) => g.key === key);
  const drop = (list, rec) => list.splice(list.indexOf(rec), 1);

  function reconcile(d) {
    const now = d.at_ms ?? 0;
    const list = d.agents ?? null;
    // Without the field, only the agents of the sessions are there.
    const present = new Set(list ? list.map((a) => a.agent) : d.sessions.map((s) => agentOf(s.key)));
    const shown = new Set(d.sessions.map((s) => s.key));
    const left = [];

    // Sessions that are gone free their robot; the robot waits ten seconds.
    for (const rec of people) {
      if (!rec.s || shown.has(rec.s)) continue;
      back.set(rec.s, { key: rec.key, at: now });
      rec.s = null;
    }
    for (const g of [...guests]) {
      if (!g.s || shown.has(g.s)) continue;
      back.set(g.s, { key: g.key, at: now });
      g.s = null;
      g.left = now;
    }
    for (const [key, old] of back) if (now - old.at > BACK_MS) back.delete(key);

    // Agents gone from the list for three readings, without a session, leave;
    // without the field they leave at once, for there is no other list.
    for (const rec of [...people]) {
      if (present.has(rec.agent)) { rec.absent = 0; continue; }
      if (rec.s) continue;
      if (list && ++rec.absent < AWAY) continue;
      drop(people, rec);
      byAgent.delete(rec.agent);
      left.push(rec.key);
    }
    for (const a of present) {
      if (byAgent.has(a)) continue;
      const rec = { key: a, agent: a, s: null, absent: 0, open: false, fresh: true };
      people.push(rec);
      byAgent.set(a, rec);
    }
    for (const rec of people) rec.open = list ? (list.find((a) => a.agent === rec.agent)?.is_open ?? false) : false;

    // Every session takes a robot: its own one within ten seconds, else its
    // free resident, else a guest.
    for (const s of d.sessions) {
      const agent = agentOf(s.key);
      if (people.some((r) => r.s === s.key) || guests.some((g) => g.s === s.key)) continue;
      const rec = byAgent.get(agent);
      const old = back.get(s.key);
      const held = old && now - old.at <= BACK_MS ? find(old.key) : null;
      if (held?.s === s.key) continue;
      if (held && !held.s) {
        held.s = s.key;
        back.delete(s.key);
        continue;
      }
      if (rec && !rec.s) {
        rec.s = s.key;
        back.delete(s.key);
        continue;
      }
      const g = { key: agent + ":guest" + (++seq), agent, s: s.key, left: null, fresh: true };
      guests.push(g);
    }
    // Guests without a session wait at the door for the ten seconds, then go.
    for (const g of [...guests]) {
      if (g.s || now - g.left <= BACK_MS) continue;
      drop(guests, g);
      left.push(g.key);
    }
    // The view: fresh plain objects, so a caller cannot reach into the state.
    const bots = [];
    const arrived = [];
    const add = (r) => {
      bots.push({ key: r.key, agent: r.agent, guest: r.key !== r.agent, s: r.s,
        state: r.s ? "working" : r.key !== r.agent ? "leaving" : r.open ? "open" : "resting" });
      if (r.fresh) arrived.push({ key: r.key, working: !!r.s });
    };
    for (const r of people) add(r);
    for (const g of guests) add(g);
    arrived.sort((a, b) => a.working === b.working ? 0 : a.working ? -1 : 1);
    for (const r of people) r.fresh = false;
    for (const g of guests) g.fresh = false;
    return {
      bots,
      arrived: arrived.map((a) => a.key),
      left,
      resting: people.filter((r) => !r.s).length,
      empty: (list ?? []).length === 0 && d.sessions.length === 0
    };
  }

  return { reconcile, remembered: () => people.length + guests.length + back.size };
}
