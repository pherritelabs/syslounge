import { consoleFace } from "./console.js";
import * as T from "three";
import { text } from "./kit.js";
import { light, intensity } from "../lights.js";

// Pure figures: which signs the row shows and how each one is coloured.
export const SIGNS = 8;
export function signs(servers) {
  const over = servers.length - SIGNS;
  // Keep abandoned listeners in view even when newer entries overflow.
  const entries = servers.map((s,i) => ({s,i}));
  if (over > 0) entries.sort((a,b) => Number(b.s.session_over) - Number(a.s.session_over));
  return entries.slice(0, SIGNS).concat(over > 0 ? [{ s: null, i: SIGNS, over }] : []);
}
export function tint(d, s) {
  const lit = light(d, s || {});
  return { color: s?.session_over ? "#" + new T.Color(lit.color).lerp(new T.Color("#e6edf5"), 0.5).getHexString() : lit
    .color, stripe: lit.stripe };
}

export function boardLayout(servers, width) {
  const list = signs(servers).filter(entry => entry.s);
  const rows = list.length > 3 ? 2 : 1;
  const cols = Math.ceil(list.length / rows) || 1;
  const w = width / cols, h = 1.46 / rows;
  return list.map(({s,i},slot) => ({s,i,x:slot % cols * w,y:.52 + Math.floor(slot / cols) * h,w,h}));
}

function drawSign(g, d, {s,x,y,w,h}, strength) {
  const {color,stripe} = tint(d,s);
  const roomy = h > 1;
  g.fillStyle = "#162635";
  g.beginPath();
  g.roundRect(x+.045,y+.04,w-.09,h-.08,.07);
  g.fill();
  const single = w > 7;
  const cy = y + h * (single ? .5 : roomy ? .36 : s.session_over ? .31 : .5);
  const left = x+.19, right = single ? x+w*.48 : x+w-.19;

  g.globalAlpha = strength;
  g.fillStyle = color;
  g.fillRect(left,cy-.158,.085,.316);
  if (stripe) {
    g.fillStyle = "#132433";
    for (let i=-1;i<=1;i++) {
      g.beginPath();
      g.moveTo(left,cy+i*.086);
      g.lineTo(left+.085,cy+i*.086-.06);
      g.lineWidth = .025;
      g.strokeStyle = g.fillStyle;
      g.stroke();
    }
  }
  g.globalAlpha = 1;
  const size = roomy ? .406 : .32;
  const portWidth = roomy ? 1.16 : .85;
  text(g,s.name,left+.18,cy,size,"#f8fafb",right-left-.21-portWidth);
  text(g,":"+s.port,right,cy,size,"#cfdfec",portWidth,"right");
  if (s.session_over) {
    const mid = single ? cy : y+h*.75;
    const height = single ? .65 : roomy ? .38 : .232;
    const badgeX = single ? x+w*.76 : x+w/2;
    const badgeW = single ? 3.25 : w-.38;
    g.fillStyle = "#ffdf97";
    g.beginPath();
    g.roundRect(badgeX-badgeW/2,mid-height/2,badgeW,height,.065);
    g.fill();
    text(g,"!   Left running",badgeX,mid,single ? .375 : roomy ? .295 : .212,"#172230",w-.55,"center");
  } else if (roomy) {
    g.fillStyle = "#233949";
    g.fillRect(left,y+h*.74,w-.38,.068);
    g.globalAlpha = strength;
    g.fillStyle = color;
    g.fillRect(left,y+h*.74,w-.38,.068);
    g.globalAlpha = 1;
  }
}

export function servers(k,d,plan) {
  const board = plan.front.board;
  if (!board) return;
  let cells = [], current = d;
  const strength = [];
  const face = consoleFace(k,board,(g,data,w,h) => {
    current = data;
    cells = boardLayout(data.servers ?? [], w);
    g.fillStyle = "#0e1924";
    g.fillRect(0,0,w,h);
    text(g,"Servers",.17,.265,.34,"#bbcddd");
    if (data.servers.length > SIGNS) text(g,"+"+(data.servers.length-SIGNS)+" more",w-.17,.265,.29,"white",2,"right");
    if (!cells.length) text(g,data.hasServers ? "None running" : "Not measured yet",.17,1.16,.37,"#a3b6c6");
    for (const cell of cells) drawSign(g,data,cell,strength[cell.i] ?? 1);
  });
  const map = face.material.map;
  k.frames.push((dt,t,calm) => {
    const g = map.image.getContext("2d");
    for (const cell of cells) {
      strength[cell.i] ??= 1;
      const delta = intensity(k.selected,cell.s.owner) - strength[cell.i];
      if (Math.abs(delta) < .002) continue;
      strength[cell.i] += delta * (1 - Math.exp(-dt*(calm ? 1 : 5)));
      drawSign(g,current,cell,strength[cell.i]);
      map.needsUpdate = true;
    }
  });
  face.userData.pickAt = uv => {
    const x = uv.x*(board.w-.22), y = (1-uv.y)*1.98;
    const hit = cells.find(c => x>=c.x && x<c.x+c.w && y>=c.y && y<c.y+c.h);
    return hit ? "srv"+hit.i : "Servers";
  };
  k.picks.push(face);
  k.anchor("Servers", board.x, 1.0, 9.42, board.w, 2.2, 1.6);
}
