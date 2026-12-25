import type { CollectionMetaDoc, FolderMetaDoc, MetaDoc, RequestDoc } from './types'

/**
 * 后端序列化时空集合字段整个省略（serde skip_serializing_if，git 友好
 * 的最小 YAML），而前端类型契约要求这些字段存在。所有从 IPC 进入
 * 标签页的文档先过这里补齐默认值——否则编辑器组件会在 undefined 上
 * 崩溃（表现为白屏）。
 */

export function normalizeRequestDoc<T extends RequestDoc>(doc: T): T {
  return {
    ...doc,
    method: doc.method ?? 'GET',
    url: doc.url ?? '',
    query: doc.query ?? [],
    headers: doc.headers ?? [],
    extract: doc.extract ?? [],
    assert: doc.assert ?? [],
  }
}

export function normalizeMetaDoc(doc: MetaDoc): MetaDoc {
  const base = {
    ...doc,
    headers: doc.headers ?? [],
    order: doc.order ?? [],
  }
  if (base.type === 'collection') {
    return { ...base, variables: (base as CollectionMetaDoc).variables ?? {} }
  }
  return base as FolderMetaDoc
}
