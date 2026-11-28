// Draws the app and tray icons into icons/: a hat inside a ring, on a black rounded square. The ring is drawn a little used
// (what is left goes clockwise from 12 o'clock; the rest is a dark groove). The running app draws the tray icon itself with
// what is left now (src/ringicon.rs, the same shapes); these files are its look before anything is read.
// Run: node scripts/make-icons.mjs   (from clients/windows)
import { deflateSync } from "node:zlib";
import { mkdirSync, writeFileSync } from "node:fs";

// The shapes, in a 64 × 64 box (src/ringicon.rs and the macOS menu bar icon use the same numbers)
const CROWN = "M19 39 C19 30 20 23 24 19.5 C27 17 29.5 20 32 20 C34.5 20 37 17 40 19.5 C44 23 45 30 45 39 Z";
const BRIM = "M5 40.5 C5 36.5 15 37.5 32 37.5 C49 37.5 59 36.5 59 40.5 C59 45 46 46.5 32 46.5 C18 46.5 5 45 5 40.5 Z";
const BAND = [19.4, 31.5, 25.2, 5]; // x, y, w, h (large sizes only)
const CORNER = 14;
/** Large sizes: a thin ring and a hat band; small ones: a thicker ring, a slightly larger hat, no band */
const look = (size) =>
  size >= 48 ? { r: 24, stroke: 5, hat: 0.62, band: true } : { r: 24.5, stroke: 6.75, hat: 0.67, band: false };
/** What the ring shows in these files: a little used */
const LEFT = 0.72;

const BG = [0x11, 0x11, 0x14], GROOVE = [0x2a, 0x2a, 0x2d], RING = [0x9a, 0xa0, 0xff], HAT = [0xff, 0xff, 0xff], BANDC = [0x34, 0x34, 0x3a];

/** A path of M, C and Z commands as a polygon (each curve cut into straight pieces) */
function polygon(d) {
  const n = d.match(/-?\d*\.?\d+/g).map(Number);
  const pts = [[n[0], n[1]]];
  for (let i = 2; i + 5 < n.length; i += 6) {
    const [x0, y0] = pts[pts.length - 1];
    const [x1, y1, x2, y2, x3, y3] = n.slice(i, i + 6);
    for (let k = 1; k <= 24; k++) {
      const t = k / 24, u = 1 - t;
      pts.push([
        u * u * u * x0 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t * t * t * x3,
        u * u * u * y0 + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t * t * t * y3,
      ]);
    }
  }
  return pts;
}
const inside = (poly, x, y) => {
  let c = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const [xi, yi] = poly[i], [xj, yj] = poly[j];
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) c = !c;
  }
  return c;
};
const crown = polygon(CROWN), brim = polygon(BRIM);

/** The colour at a point of the 64 box, or null outside the square */
function at(x, y, l) {
  const dx = Math.max(CORNER - x, 0, x - (64 - CORNER)), dy = Math.max(CORNER - y, 0, y - (64 - CORNER));
  if (dx * dx + dy * dy > CORNER * CORNER) return null;
  // the hat, scaled about (32, 33)
  const hx = 32 + (x - 32) / l.hat, hy = 33 + (y - 33) / l.hat;
  if (inside(crown, hx, hy) || inside(brim, hx, hy)) {
    const [bx, by, bw, bh] = BAND;
    return l.band && hx >= bx && hx <= bx + bw && hy >= by && hy <= by + bh && inside(crown, hx, hy) ? BANDC : HAT;
  }
  const d = Math.hypot(x - 32, y - 32);
  if (Math.abs(d - l.r) <= l.stroke / 2) {
    const a = (Math.atan2(x - 32, -(y - 32)) + 2 * Math.PI) % (2 * Math.PI);
    return a <= LEFT * 2 * Math.PI ? RING : GROOVE;
  }
  return BG;
}

/** RGBA pixels of the icon at size s (supersampled) */
function draw(s) {
  const px = Buffer.alloc(s * s * 4);
  const l = look(s), q = s <= 32 ? 8 : 4, k = 64 / s;
  for (let y = 0; y < s; y++) {
    for (let x = 0; x < s; x++) {
      let r = 0, g = 0, b = 0, n = 0;
      for (let sy = 0; sy < q; sy++) {
        for (let sx = 0; sx < q; sx++) {
          const c = at((x + (sx + 0.5) / q) * k, (y + (sy + 0.5) / q) * k, l);
          if (!c) continue;
          r += c[0]; g += c[1]; b += c[2]; n++;
        }
      }
      const i = (y * s + x) * 4;
      if (n) { px[i] = Math.round(r / n); px[i + 1] = Math.round(g / n); px[i + 2] = Math.round(b / n); }
      px[i + 3] = Math.round((n / (q * q)) * 255);
    }
  }
  return px;
}

const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc32 = (buf) => {
  let c = 0xffffffff;
  for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const chunk = (type, data) => {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
};

function png(s) {
  const raw = draw(s);
  const rows = Buffer.alloc(s * (s * 4 + 1));
  for (let y = 0; y < s; y++) {
    rows[y * (s * 4 + 1)] = 0;
    raw.copy(rows, y * (s * 4 + 1) + 1, y * s * 4, (y + 1) * s * 4);
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(s, 0);
  ihdr.writeUInt32BE(s, 4);
  ihdr[8] = 8; ihdr[9] = 6; ihdr[10] = 0; ihdr[11] = 0; ihdr[12] = 0;
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(rows)), chunk("IEND", Buffer.alloc(0))]);
}

function ico(sizes) {
  const images = sizes.map(png);
  const header = Buffer.alloc(6 + 16 * sizes.length);
  header.writeUInt16LE(0, 0); header.writeUInt16LE(1, 2); header.writeUInt16LE(sizes.length, 4);
  let offset = header.length;
  sizes.forEach((s, i) => {
    const e = 6 + i * 16;
    header[e] = s >= 256 ? 0 : s; header[e + 1] = s >= 256 ? 0 : s; header[e + 2] = 0; header[e + 3] = 0;
    header.writeUInt16LE(1, e + 4); header.writeUInt16LE(32, e + 6);
    header.writeUInt32LE(images[i].length, e + 8); header.writeUInt32LE(offset, e + 12);
    offset += images[i].length;
  });
  return Buffer.concat([header, ...images]);
}

mkdirSync("icons", { recursive: true });
writeFileSync("icons/icon.png", png(256));
writeFileSync("icons/tray.png", png(32));
writeFileSync("icons/icon.ico", ico([16, 24, 32, 48, 64, 256]));
console.log("icons/icon.png, icons/tray.png, icons/icon.ico");
