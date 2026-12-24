// 内置脚本库打包（LP4-05，技术文档 6.6）。
// 产物为 IIFE 自执行文件，设置全局名，供编译期 include_str! 嵌入、
// 脚本沙箱内 eval 后挂到 globalThis，再由 require(name) 返回。
//
// uuid 依赖 crypto.getRandomValues——由沙箱的 Rust 侧在 eval 前注入。
//
// 用法：cd scripts/vendor-js && pnpm install && pnpm build
import { build } from 'esbuild'
import { mkdirSync } from 'node:fs'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = dirname(fileURLToPath(import.meta.url))
const outDir = resolve(root, '../../crates/lanpostman-core/vendor/js')
mkdirSync(outDir, { recursive: true })

const libs = [
  { entry: 'crypto-js', global: 'CryptoJS', out: 'cryptojs.iife.js' },
  { entry: 'lodash', global: '_', out: 'lodash.iife.js' },
  { entry: 'moment', global: 'moment', out: 'moment.iife.js' },
  // uuid 的 ESM 入口需要 Named Exports——用包装入口提供 v4
  {
    entry: resolve(root, 'uuid-entry.js'),
    global: '__uuid',
    out: 'uuid.iife.js',
  },
]

for (const lib of libs) {
  await build({
    entryPoints: [lib.entry],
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
