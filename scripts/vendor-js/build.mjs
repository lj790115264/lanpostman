// 内置脚本库打包（LP4-01/LP4-05，技术文档 6.6）。
// 产物为 IIFE 自执行文件，设置全局名，供编译期 include_str! 嵌入、
// 脚本沙箱内 eval 后挂到 globalThis。
//
// 用法：cd scripts/vendor-js && pnpm install && pnpm build
import { build } from 'esbuild'
import { mkdirSync } from 'node:fs'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = dirname(fileURLToPath(import.meta.url))
const outDir = resolve(root, '../../crates/script-lab/vendor')
mkdirSync(outDir, { recursive: true })

const libs = [
  { entry: 'crypto-js', global: 'CryptoJS', out: 'cryptojs.iife.js' },
]

for (const lib of libs) {
  await build({
    entryPoints: [resolve(root, 'node_modules', lib.entry)],
    bundle: true,
    format: 'iife',
    globalName: lib.global,
    minify: true,
    target: 'es2022',
    outfile: resolve(outDir, lib.out),
    logLevel: 'info',
  })
}
console.log('built to', outDir)
