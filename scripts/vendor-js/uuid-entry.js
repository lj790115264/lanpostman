// uuid 的打包入口：默认导出 + 具名 v4，供 IIFE 全局名 __uuid 暴露。
import { v4, v5 } from 'uuid'

export default { v4, v5 }
export { v4, v5 }
