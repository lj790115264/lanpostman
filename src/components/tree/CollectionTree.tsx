import { useEffect, useState } from 'react'
import {
  DndContext,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
  type DragEndEvent,
} from '@dnd-kit/core'
import { SortableContext, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable'
import * as api from '../../api/commands'
import { isTauri } from '../../api/client'
import type { CollectionNode, IpcError, TreeNode } from '../../api/types'
import Prompt from '../common/Prompt'
import { useTabsStore } from '../../stores/tabs'
import { useWorkspaceStore } from '../../stores/workspace'

interface MenuState {
  x: number
  y: number
  node: CollectionNode | TreeNode
}

function parentDirOf(path: string): string | null {
  const idx = Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'))
  return idx === -1 ? null : path.slice(0, idx)
}

/** 侧栏：工作区打开、集合树（LP2-09）+ 右键菜单（LP3-01/02）+ 拖拽排序（LP3-02）。 */
export default function CollectionTree() {
  const { snapshot, root, expanded, toggleExpand, openWithDialog, rescan, persistUiSoon } =
    useWorkspaceStore()
  const openRequest = useTabsStore((s) => s.openByPath)
  const openMeta = useTabsStore((s) => s.openMeta)
  const [prompt, setPrompt] = useState<{
    kind: 'collection' | 'folder' | 'request' | 'rename'
    dir?: string
    path?: string
    initial?: string
  } | null>(null)
  const [menu, setMenu] = useState<MenuState | null>(null)

  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 5 } }))

  const create = async (
    kind: 'collection' | 'folder' | 'request',
    dir: string | undefined,
    name: string,
  ) => {
    try {
      if (kind === 'collection') {
        await api.createCollection(name)
      } else if (kind === 'folder' && dir) {
        await api.createFolder(dir, name)
      } else if (kind === 'request' && dir) {
        const path = await api.createRequest(dir, name)
        await openRequest(path)
      }
      await rescan()
      persistUiSoon()
    } catch {
      // 重名等错误：静默（后续加行内提示）
    }
  }

  const doRename = async (path: string, name: string) => {
    try {
      const newPath = await api.renameNode(path, name)
      const title = newPath.split(/[\\/]/).pop()?.replace(/\.yaml$/, '') ?? name
      useTabsStore.getState().remapPath(path, newPath, title)
      await rescan()
      persistUiSoon()
    } catch (e) {
      console.error('重命名失败', (e as IpcError).message)
    }
  }

  const doDelete = async (path: string) => {
    try {
      await api.deleteNode(path)
      const tab = useTabsStore.getState().tabs.find((t) => t.path === path)
      if (tab) useTabsStore.getState().close(tab.id)
      await rescan()
      persistUiSoon()
    } catch (e) {
      console.error('删除失败', (e as IpcError).message)
    }
  }

  const doDuplicate = async (path: string, name: string) => {
    try {
      await api.copyCollection(path, name)
      await rescan()
      persistUiSoon()
    } catch {
      // 静默
    }
  }

  const doResetOrder = async (dir: string) => {
    try {
      await api.resetOrder(dir)
      await rescan()
    } catch {
      // 静默
    }
  }

  // 拖拽结束（LP3-02）：同目录重排 → reorder；拖到目录行 → 跨目录移动
  const onDragEnd = async (e: DragEndEvent) => {
    const a = e.active.data.current as
      | { parentDir: string; displayName: string; nodePath: string }
      | undefined
    if (!a) return
    const over = e.over
    if (!over) return
    const o = over.data.current as
      | { parentDir?: string; displayName?: string; isDir?: boolean; nodePath?: string }
      | undefined
    if (!o) return

    // 跨目录移动：拖到另一个目录行上（技术文档 8.3）
    if (o.isDir && o.nodePath && o.nodePath !== a.parentDir && o.nodePath !== a.nodePath) {
      try {
        await api.moveNode(a.nodePath, o.nodePath)
        await rescan()
        persistUiSoon()
      } catch {
        // 静默
      }
      return
    }
    // 同目录重排
    const snapshot = useWorkspaceStore.getState().snapshot
    if (!snapshot) return
    const overName = o.displayName
    if (o.parentDir && overName !== undefined && o.parentDir === a.parentDir && a.displayName !== overName) {
      const names = orderOf(snapshot, a.parentDir)
      const from = names.indexOf(a.displayName)
      const to = names.indexOf(overName)
      if (from >= 0 && to >= 0) {
        names.splice(to, 0, names.splice(from, 1)[0])
        try {
          await api.reorder(a.parentDir, names)
          await rescan()
        } catch {
          // 静默
        }
      }
    }
  }

  if (!snapshot || !root) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 p-4 text-center text-sm text-neutral-500">
        <div>未打开工作区</div>
        {isTauri() ? (
          <button
            className="rounded bg-blue-600 px-3 py-1.5 text-white hover:bg-blue-700"
            onClick={() => void openWithDialog()}
          >
            打开目录
          </button>
        ) : (
          <div className="rounded bg-amber-50 px-3 py-2 text-xs text-amber-700">
            浏览器预览模式没有后端，请用桌面应用打开工作区
          </div>
        )}
        <RecentList />
      </div>
    )
  }

  const topIds = snapshot.collections.map((c) => c.path)

  return (
    <DndContext
      sensors={sensors}
      collisionDetection={closestCenter}
      onDragEnd={(e) => void onDragEnd(e)}
    >
      <div className="flex h-full flex-col">
        <div className="flex items-center gap-1 border-b border-neutral-200 px-2 py-1.5">
          <span className="truncate text-xs text-neutral-500" title={root}>
            {root.split(/[\\/]/).pop() || root}
          </span>
          <div className="ml-auto flex gap-1">
            <button
              className="rounded px-1.5 py-0.5 text-xs hover:bg-neutral-200"
              title="新建集合"
              onClick={() => setPrompt({ kind: 'collection' })}
            >
              + 集合
            </button>
            <button
              className="rounded px-1.5 py-0.5 text-xs hover:bg-neutral-200 disabled:opacity-40 disabled:hover:bg-transparent"
              title="切换工作区"
              disabled={!isTauri()}
              onClick={() => void openWithDialog()}
            >
              打开
            </button>
            <button
              className="rounded px-1.5 py-0.5 text-xs hover:bg-neutral-200"
              title="重新扫描"
              onClick={() => void rescan()}
            >
              ⟳
            </button>
          </div>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto py-1 text-sm">
          {snapshot.collections.length === 0 && (
            <div className="px-3 py-2 text-xs text-neutral-400">还没有集合</div>
          )}
          <SortableContext items={topIds} strategy={verticalListSortingStrategy}>
            {snapshot.collections.map((c) => (
              <TreeItem
                key={c.path}
                node={c}
                depth={0}
                root={root}
                expanded={expanded}
                toggleExpand={(p) => {
                  toggleExpand(p)
                  persistUiSoon()
                }}
                openRequest={openRequest}
                onNewFolder={(dir) => setPrompt({ kind: 'folder', dir })}
                onNewRequest={(dir) => setPrompt({ kind: 'request', dir })}
                onMenu={setMenu}
                onEdit={(dir) => void openMeta(dir)}
              />
            ))}
          </SortableContext>
        </div>
        <RecentList />
        {prompt && (
          <Prompt
            title={
              prompt.kind === 'collection'
                ? '新建集合'
                : prompt.kind === 'folder'
                  ? '新建文件夹'
                  : prompt.kind === 'request'
                    ? '新建请求'
                    : '重命名'
            }
            placeholder="名称"
            initialValue={prompt.initial}
            onOk={(name) => {
              if (prompt.kind === 'rename' && prompt.path) {
                void doRename(prompt.path, name)
              } else if (prompt.kind !== 'rename') {
                void create(prompt.kind, prompt.dir, name)
              }
              setPrompt(null)
            }}
            onCancel={() => setPrompt(null)}
          />
        )}
        {menu && (
          <ContextMenu
            menu={menu}
            onClose={() => setMenu(null)}
            actions={{
              rename: (node) => setPrompt({ kind: 'rename', path: node.path, initial: node.name }),
              duplicate: (node) => void doDuplicate(node.path, `${node.name} 副本`),
              resetOrder: (node) => void doResetOrder(node.path),
              newRequest: (node) => setPrompt({ kind: 'request', dir: node.path }),
              newFolder: (node) => setPrompt({ kind: 'folder', dir: node.path }),
              edit: (node) => void openMeta(node.path),
            }}
            onDeleteConfirm={(node) => void doDelete(node.path)}
          />
        )}
      </div>
    </DndContext>
  )
}

/** 从快照里取目录的直接子项显示名（请求带 .yaml，技术文档 5.4）。 */
function orderOf(snapshot: NonNullable<ReturnType<typeof useWorkspaceStore.getState>['snapshot']>, dir: string): string[] {
  const walk = (nodes: { path: string; name: string; children?: { path: string; name: string }[] }[]): string[] | null => {
    for (const n of nodes) {
      if (n.path === dir) {
        return ('children' in n ? (n as { children?: { path: string; name: string }[] }).children ?? [] : []).map(
          (c) => ('children' in c ? c.name : `${c.name}.yaml`),
        )
      }
      if ('children' in n) {
        const found = walk((n as { children?: unknown }).children as never)
        if (found) return found
      }
    }
    return null
  }
  return walk(snapshot.collections) ?? []
}

function useSortableProps(node: CollectionNode | TreeNode, root: string) {
  const parentDir = parentDirOf(node.path)
  const sortable = parentDir !== null && parentDir !== root
  const displayName = 'children' in node ? node.name : `${node.name}.yaml`
  const sortableResult = useSortable({
    id: node.path,
    data: sortable
      ? { parentDir, displayName, nodePath: node.path, isDir: 'children' in node }
      : { parentDir: null, displayName: null, nodePath: node.path, isDir: false },
    disabled: !sortable,
  })
  return { sortable, displayName, parentDir, sortableResult }
}

/** 右键菜单（LP3-01/02）。 */
function ContextMenu(props: {
  menu: MenuState
  onClose: () => void
  actions: {
    rename: (node: CollectionNode | TreeNode) => void
    duplicate: (node: CollectionNode) => void
    resetOrder: (node: CollectionNode | TreeNode) => void
    newRequest: (node: CollectionNode | TreeNode) => void
    newFolder: (node: CollectionNode | TreeNode) => void
    edit: (node: CollectionNode | TreeNode) => void
  }
  onDeleteConfirm: (node: CollectionNode | TreeNode) => void
}) {
  const { menu } = props
  const node = menu.node
  const isCollection = !('kind' in node)
  const isFolder = !isCollection && node.kind === 'folder'
  const [confirmingDelete, setConfirmingDelete] = useState(false)

  useEffect(() => {
    const close = () => props.onClose()
    window.addEventListener('click', close)
    return () => window.removeEventListener('click', close)
  })

  const item = (label: string, fn: () => void, danger = false) => (
    <button
      className={`block w-full rounded px-3 py-1.5 text-left text-xs hover:bg-neutral-100 ${
        danger ? 'text-red-600' : ''
      }`}
      onClick={() => {
        fn()
        props.onClose()
      }}
    >
      {label}
    </button>
  )

  if (confirmingDelete) {
    return (
      <Prompt
        title={`删除“${node.name}”——输入其名称确认`}
        placeholder={node.name}
        onOk={(v) => {
          if (v === node.name) props.onDeleteConfirm(node)
          props.onClose()
        }}
        onCancel={() => {
          setConfirmingDelete(false)
          props.onClose()
        }}
      />
    )
  }

  return (
    <div
      className="fixed z-50 w-44 rounded border border-neutral-200 bg-white p-1 shadow-lg"
      style={{ left: menu.x, top: menu.y }}
      onClick={(e) => e.stopPropagation()}
    >
      {isCollection && item('新建请求', () => props.actions.newRequest(node))}
      {(isCollection || isFolder) && item('新建文件夹', () => props.actions.newFolder(node))}
      {item('重命名', () => props.actions.rename(node))}
      {isCollection && item('复制集合', () => props.actions.duplicate(node as CollectionNode))}
      {isCollection && item('集合设置…', () => props.actions.edit(node))}
      {isFolder && item('文件夹设置…', () => props.actions.edit(node))}
      {(isCollection || isFolder) && item('恢复默认排序', () => props.actions.resetOrder(node))}
      {item('删除…', () => setConfirmingDelete(true), true)}
    </div>
  )
}

function RecentList() {
  const { recent, openByPath } = useWorkspaceStore()
  if (recent.length === 0) return null
  return (
    <div className="border-t border-neutral-200 px-2 py-1.5">
      <div className="mb-1 text-xs text-neutral-400">最近打开</div>
      <ul className="space-y-0.5">
        {recent.slice(0, 5).map((p) => (
          <li key={p}>
            <button
              className="w-full truncate rounded px-1.5 py-0.5 text-left text-xs hover:bg-neutral-200"
              title={p}
              onClick={() => void openByPath(p)}
            >
              {p.split(/[\\/]/).pop() || p}
            </button>
          </li>
        ))}
      </ul>
    </div>
  )
}

function TreeItem(props: {
  node: CollectionNode | TreeNode
  depth: number
  root: string
  expanded: Set<string>
  toggleExpand: (path: string) => void
  openRequest: (path: string) => Promise<void>
  onNewFolder: (dir: string) => void
  onNewRequest: (dir: string) => void
  onMenu: (menu: MenuState) => void
  onEdit: (dir: string) => void
}) {
  const { node, depth, root, expanded, toggleExpand, openRequest } = props
  const isCollection = !('kind' in node)
  const isFolder = !isCollection && node.kind === 'folder'
  const isOpen = expanded.has(node.path)
  const children = 'children' in node ? node.children : undefined
  const { sortable, sortableResult } = useSortableProps(node, root)
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = sortableResult

  const rowProps = sortable
    ? {
        ref: setNodeRef,
        style: {
          transform: transform
            ? `translate3d(${transform.x}px, ${transform.y}px, 0)`
            : undefined,
          transition,
          opacity: isDragging ? 0.5 : undefined,
        },
        ...attributes,
        ...listeners,
      }
    : {}

  return (
    <div>
      <div
        {...rowProps}
        className="group flex cursor-pointer items-center gap-1 rounded px-1.5 py-0.5 hover:bg-neutral-200"
        style={{
          paddingLeft: depth * 14 + 6,
          ...(sortable
            ? {
                transform: transform
                  ? `translate3d(${transform.x}px, ${transform.y}px, 0)`
                  : undefined,
                transition,
                opacity: isDragging ? 0.5 : undefined,
              }
            : {}),
        }}
        onClick={() => {
          if ('children' in node) {
            toggleExpand(node.path)
          } else if (node.kind === 'request') {
            void openRequest(node.path)
          }
        }}
        onContextMenu={(e) => {
          e.preventDefault()
          props.onMenu({ x: e.clientX, y: e.clientY, node })
        }}
      >
        {'children' in node ? (
          <span className="w-3 text-[10px] text-neutral-500">{isOpen ? '▾' : '▸'}</span>
        ) : (
          <span className="w-3 text-[10px] text-neutral-400">•</span>
        )}
        <span className="truncate" title={node.path}>
          {node.name}
        </span>
        {'children' in node && (
          <span className="ml-auto hidden gap-1 group-hover:flex">
            <button
              className="rounded px-1 text-[10px] hover:bg-neutral-300"
              title="新建请求"
              onClick={(e) => {
                e.stopPropagation()
                props.onNewRequest(node.path)
              }}
            >
              +请求
            </button>
            {isFolder && (
              <button
                className="rounded px-1 text-[10px] hover:bg-neutral-300"
                title="新建文件夹"
                onClick={(e) => {
                  e.stopPropagation()
                  props.onNewFolder(node.path)
                }}
              >
                +夹
              </button>
            )}
            <button
              className="rounded px-1 text-[10px] hover:bg-neutral-300"
              title={isCollection ? '集合设置' : '文件夹设置'}
              onClick={(e) => {
                e.stopPropagation()
                props.onEdit(node.path)
              }}
            >
              ⚙
            </button>
          </span>
        )}
      </div>
      {'children' in node && isOpen && (
        <div>
          {children?.length === 0 && (
            <div
              className="py-0.5 text-xs text-neutral-400"
              style={{ paddingLeft: (depth + 1) * 14 + 22 }}
            >
              空
            </div>
          )}
          {children && (
            <SortableContext
              items={children.map((c) => c.path)}
              strategy={verticalListSortingStrategy}
            >
              {children.map((child) => (
                <TreeItem
                  key={child.path}
                  node={child}
                  depth={depth + 1}
                  root={root}
                  expanded={expanded}
                  toggleExpand={toggleExpand}
                  openRequest={openRequest}
                  onNewFolder={props.onNewFolder}
                  onNewRequest={props.onNewRequest}
                  onMenu={props.onMenu}
                  onEdit={props.onEdit}
                />
              ))}
            </SortableContext>
          )}
        </div>
      )}
    </div>
  )
}

/** 侧栏：工作区打开、集合树（LP2-09）+ 右键菜单（LP3-01/02）。 */
