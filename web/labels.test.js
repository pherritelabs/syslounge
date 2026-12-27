import { test } from "node:test";
import assert from "node:assert/strict";
import { spreadLabels, insideWindow, labelList } from "./labels.js";
import { snapshot } from "./dev/made-up.js";

// One label above its anchor, like a tag.
const rect = (it, lift) => [it.x - it.w / 2, it.y - 8 - lift - it.h, it.x + it.w / 2, it.y - 8 - lift];

test("the labels name every place in at most eight words", () => {
  const withoutServers = snapshot(0, { pc: "laptop" });
  assert(!labelList(withoutServers).find((l) => l.id === "Servers"), "Servers label must be absent without servers");
  const d = snapshot(0, { pc: "laptop", servers: true });
  const list = labelList(d);
  for (const [id, word] of [["Files", "Files"], ["Computers", "Computers"], ["Internet", "Internet"],
    ["Whiteboard", "Whiteboard"], ["Rug", "Rug"], ["Sofa", "Sofa"], ["Processor", "Processor"], ["Memory", "Memory"],
    ["Servers", "Servers"], ["Battery", "Battery"]]) {
    const hit = list.find((l) => l.id === id);
    assert(hit, id + " has no label");
    assert.equal(hit.word, word);
    assert(hit.text.split(/\s+/).length <= 8, id + " is too many words: " + hit.text);
  }
  // A drive and a card carry their own name.
  assert(list.find((l) => l.id === "drive0" && l.word === "System"));
  assert(list.find((l) => l.id.startsWith("gpu0")));
  // Memory says the real size of a cell.
  const gb = d.machine.memory_total / 2 ** 30;
  assert(labelList(d).find((l) => l.id === "Memory").text.includes(String(Math.max(1, 2 ** Math.ceil(Math.log2(gb / 128))))));
});

test("one label at a time never leaves the window and never covers another", () => {
  const d = snapshot(0);
  const list = labelList(d);
  // The size a label of this text takes on the page; the anchors stay clear
  // of the edges, so the window check is about the spread and not the anchor.
  const size = (l) => ({ w: 40 + l.word.length * 8 + l.text.length * 7, h: 30 });
  for (const [width, height] of [[1600, 900], [1024, 768]]) {
    // All the anchors at once, crowded together: the spread must part them.
    const items = list.map((l, i) => ({ ...l, ...size(l), x: 190 + (i * 137) % (width - 380), y: 120 + (i * 89) % (height - 240) }));
    const lifts = spreadLabels(items, width, height);
    const boxes = items.map((it, i) => {
      const r = rect(it, lifts[i]);
      assert(r[0] >= 4 && r[2] <= width - 4 && r[1] >= 4 && r[3] <= height - 4, "out of the window at " + width);
      return r;
    });
    for (let i = 0; i < boxes.length; i++) for (let j = i + 1; j < boxes.length; j++) {
      const a = boxes[i], b = boxes[j];
      const apart = a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1];
      assert(apart, "labels " + items[i].id + " and " + items[j].id + " cover each other at " + width);
    }
  }
  // A label near the edge is pulled inside, not left half outside.
  const [l] = insideWindow([{ x: 6, y: 10, w: 120, h: 30 }], 300, 200);
  assert(l[0] >= 4 && l[2] <= 296 && l[1] >= 4 && l[3] <= 196);
});