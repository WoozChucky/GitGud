// Regenerate app/src-tauri/icons/icon.ico (32x32, teal donut on dark bg).
// Usage: node tools/gen-icon.js  (run from repo root)
const fs = require('fs');
const path = require('path');

const W = 32, H = 32;
const bgRgb = [27, 31, 43];     // #1b1f2b
const tealRgb = [45, 212, 191]; // #2dd4bf

// Pixel data: bottom-up rows, BGRA.
const pixels = Buffer.alloc(W * H * 4);
for (let y = 0; y < H; y++) {
  for (let x = 0; x < W; x++) {
    const dx = x - 15.5, dy = y - 15.5;
    const d = Math.sqrt(dx * dx + dy * dy);
    const rgb = d <= 12 && d >= 5.5 ? tealRgb : bgRgb;
    const row = H - 1 - y; // bottom-up
    const i = (row * W + x) * 4;
    pixels[i] = rgb[2];     // B
    pixels[i + 1] = rgb[1]; // G
    pixels[i + 2] = rgb[0]; // R
    pixels[i + 3] = 255;    // A
  }
}

const andMask = Buffer.alloc((W / 8) * H); // all zeros = opaque

// BITMAPINFOHEADER (40 bytes); biHeight = 2 * H (XOR + AND mask).
const bmpHeader = Buffer.alloc(40);
bmpHeader.writeUInt32LE(40, 0);
bmpHeader.writeInt32LE(W, 4);
bmpHeader.writeInt32LE(H * 2, 8);
bmpHeader.writeUInt16LE(1, 12);  // planes
bmpHeader.writeUInt16LE(32, 14); // bpp
bmpHeader.writeUInt32LE(0, 16);  // BI_RGB
bmpHeader.writeUInt32LE(pixels.length + andMask.length, 20);

const bmp = Buffer.concat([bmpHeader, pixels, andMask]);

// ICONDIR + ICONDIRENTRY.
const header = Buffer.alloc(6);
header.writeUInt16LE(0, 0);
header.writeUInt16LE(1, 2); // type: icon
header.writeUInt16LE(1, 4); // count
const entry = Buffer.alloc(16);
entry.writeUInt8(W, 0);
entry.writeUInt8(H, 1);
entry.writeUInt8(0, 2);  // colors
entry.writeUInt8(0, 3);  // reserved
entry.writeUInt16LE(1, 4);  // planes
entry.writeUInt16LE(32, 6); // bpp
entry.writeUInt32LE(bmp.length, 8);
entry.writeUInt32LE(22, 12); // offset

const ico = Buffer.concat([header, entry, bmp]);
const out = path.join(__dirname, '..', 'app', 'src-tauri', 'icons', 'icon.ico');
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, ico);
console.log('wrote', out, ico.length, 'bytes');