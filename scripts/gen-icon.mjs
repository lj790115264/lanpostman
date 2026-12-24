import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'

// 生成最小的 32x32 32bpp icon.ico（纯色方块），供 Windows 资源编译使用。
// 正式图标在 LP6-03 替换。

const size = 32
const outPath = resolve(import.meta.dirname, '../src-tauri/icons/icon.ico')
mkdirSync(dirname(outPath), { recursive: true })

// 像素自底向上，BGRA；纯色所以顺序无所谓
const bgra = [0x25, 0x63, 0xeb, 0xff] // #2563eb
const pixelData = Buffer.alloc(size * size * 4)
for (let i = 0; i < size * size; i++) {
  pixelData.set(bgra, i * 4)
}
// AND 掩码：1bpp，每行 32 位 = 4 字节，全 0 表示不透明
const andMask = Buffer.alloc(size * (size / 8))

const bmp = Buffer.alloc(40)
bmp.writeUInt32LE(40, 0) // biSize
bmp.writeInt32LE(size, 4) // biWidth
bmp.writeInt32LE(size * 2, 8) // biHeight：XOR + AND 两块
bmp.writeUInt16LE(1, 12) // biPlanes
bmp.writeUInt16LE(32, 14) // biBitCount
bmp.writeUInt32LE(0, 16) // biCompression
bmp.writeUInt32LE(pixelData.length + andMask.length, 20) // biSizeImage

const bytesInRes = bmp.length + pixelData.length + andMask.length
const entry = Buffer.alloc(16)
entry.writeUInt8(size, 0) // 宽
entry.writeUInt8(size, 1) // 高
entry.writeUInt8(0, 2) // 调色板数
entry.writeUInt8(0, 3) // 保留
entry.writeUInt16LE(1, 4) // planes
entry.writeUInt16LE(32, 6) // bpp
entry.writeUInt32LE(bytesInRes, 8)
entry.writeUInt32LE(6 + 16, 12) // 数据偏移

const dir = Buffer.alloc(6)
dir.writeUInt16LE(0, 0) // 保留
dir.writeUInt16LE(1, 2) // 类型：图标
dir.writeUInt16LE(1, 4) // 数量

writeFileSync(outPath, Buffer.concat([dir, entry, bmp, pixelData, andMask]))
console.log(`written ${outPath} (${6 + 16 + bytesInRes} bytes)`)
