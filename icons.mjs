// Render the NeoKey keycap at each native size, with wider strokes in the tray.
import { deflateSync } from 'node:zlib'
import { writeFileSync } from 'node:fs'

function uint(n) { const b=Buffer.alloc(4); b.writeUInt32BE(n>>>0); return b }
function chunk(type,data) {
  const part=Buffer.concat([Buffer.from(type),data])
  let crc=0xffffffff
  for(const b of part){
    crc^=b
    for(let i=0;i<8;i++)crc=crc&1?(crc>>>1)^0xedb88320:crc>>>1
  }
  return Buffer.concat([uint(data.length),part,uint(~crc)])
}

function blend(from, to, amount) {
  const t = Math.min(1, Math.max(0, amount))
  return from.map((channel, i) => channel + (to[i] - channel) * t)
}

// Signed distance to a rounded rectangle in a 64-unit design grid.
function box(x, y, halfWidth, halfHeight, radius) {
  const dx = Math.abs(x) - halfWidth + radius
  const dy = Math.abs(y) - halfHeight + radius
  return Math.hypot(Math.max(dx, 0), Math.max(dy, 0)) + Math.min(Math.max(dx, dy), 0) - radius
}

function keycap(x, y, small) {
  const edge = box(x, y, 30, 29, 13)
  if (edge > 0) return null

  const top = box(x, y + 3.5, 27.5, 24.5, 10.5)
  if (top > 0) {
    const side = blend([12, 117, 140], [15, 191, 168], (x + 30) / 60)
    const base = blend(side, [16, 82, 111], (y - 21) / 12)
    return blend(base, [110, 242, 222], Math.max(0, (-x - y) / 48) * .95)
  }

  const face = blend([181, 255, 221], [51, 214, 213], (x + 1.8 * y + 66) / 121)
  const rim = blend(face, [244, 255, 250], .72 * Math.max(0, 1 + top / 1.4))
  // The cap legend is a single slanted N, with the diagonal cut as a broad ribbon.
  const v = y + 3.5
  const u = x + v * .11
  const bar = small ? 5 : 4.35
  const stem = box(Math.abs(u) - 10.8, v, bar, 15, 1.9)
  const diagonal = Math.max(Math.abs(u - v * .72) - bar, Math.abs(v) - 15, Math.abs(u) - 10.8)
  if (Math.min(stem, diagonal) > 0) return rim
  return blend([21, 48, 66], [8, 25, 47], (v + 15) / 30)
}

function render(size) {
  const pixels = Buffer.alloc(size * (4 * size + 1))
  const samples = size <= 48 ? 8 : 4
  let offset = 0
  for (let row = 0; row < size; row++) {
    offset++ // PNG filter byte
    for (let col = 0; col < size; col++) {
      const rgb = [0, 0, 0]
      let covered = 0
      for (let sy = 0; sy < samples; sy++) {
        for (let sx = 0; sx < samples; sx++) {
          const x = ((col + (sx + .5) / samples) / size - .5) * 64
          const y = ((row + (sy + .5) / samples) / size - .5) * 64
          const color = keycap(x, y, size <= 24)
          if (!color) continue
          covered++
          for (let i = 0; i < 3; i++) rgb[i] += color[i]
        }
      }
      for (const value of rgb) pixels[offset++] = Math.round(value / (covered || 1))
      pixels[offset++] = Math.round(255 * covered / (samples * samples))
    }
  }
  return Buffer.concat([
    Buffer.from('89504e470d0a1a0a', 'hex'),
    chunk('IHDR', Buffer.concat([uint(size), uint(size), Buffer.from([8, 6, 0, 0, 0])])),
    chunk('IDAT', deflateSync(pixels)),
    chunk('IEND', Buffer.alloc(0))
  ])
}

const sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
const pngs = sizes.map(render)
const header = Buffer.alloc(6 + 16 * sizes.length)
header.writeUInt16LE(1, 2)
header.writeUInt16LE(sizes.length, 4)
let start = header.length
sizes.forEach((size, i) => {
  const offset = 6 + 16 * i
  header[offset] = header[offset + 1] = size % 256
  header.writeUInt16LE(1, offset + 4)
  header.writeUInt16LE(32, offset + 6)
  header.writeUInt32LE(pngs[i].length, offset + 8)
  header.writeUInt32LE(start, offset + 12)
  start += pngs[i].length
})
writeFileSync('src-tauri/icons/icon.ico', Buffer.concat([header, ...pngs]))
writeFileSync('src-tauri/icons/icon.png', pngs.at(-1))
writeFileSync('ui/brand.png', pngs[sizes.indexOf(128)])

// ICNS stores each 1x and Retina image as a separate PNG chunk.
const iconImages = new Map(sizes.map((size, i) => [size, pngs[i]]))
function icnsChunk(type, data) {
  return Buffer.concat([Buffer.from(type), uint(8 + data.length), data])
}
const macSizes = {
  icp4: 16, icp5: 32, icp6: 64, ic07: 128, ic08: 256, ic09: 512,
  ic11: 32, ic12: 64, ic13: 256, ic14: 512, ic10: 1024
}
const images = Object.entries(macSizes).map(([type, size]) => {
  if (!iconImages.has(size)) iconImages.set(size, render(size))
  return icnsChunk(type, iconImages.get(size))
})
writeFileSync('src-tauri/icons/icon.icns', icnsChunk('icns', Buffer.concat(images)))
