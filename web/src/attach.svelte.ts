// Files on their way into a chat: one policy for the message box and every quick start. Nothing is refused by its
// type; one file can be 25 MB. The server says what a file is (src/files.rs). Here it is uploaded or found by its
// path, shown, and handed to the message that takes it along.
import { api, ApiError, message, type ChatFile, type FileKind } from './api'

export const LIMIT = 25 * 1024 * 1024
type Saved = ChatFile & { mime: string }
export interface Item {
  key: number
  name: string
  bytes: number
  picture: boolean
  /** Where the picture is shown from: this window until the server has it. */
  src?: string
  saved?: Saved
  /** Why it is not added. */
  bad?: string
}
export type Match = { path: string; folder: boolean }

const pictures = /\.(png|jpe?g|gif|webp|avif|svg|bmp)$/i
const names: Record<string, string> = {
  md: 'Markdown', markdown: 'Markdown', txt: 'Text', log: 'Log', json: 'JSON', csv: 'CSV', tsv: 'TSV', pdf: 'PDF', yaml: 'YAML', yml: 'YAML',
  toml: 'TOML', xml: 'XML', html: 'HTML', css: 'CSS', js: 'JavaScript', ts: 'TypeScript', svelte: 'Svelte', rs: 'Rust', py: 'Python', sh: 'Shell',
  sql: 'SQL', diff: 'Diff', patch: 'Patch',
}
const ending = (name: string) => (name.match(/\.([a-z0-9]+)$/i)?.[1] ?? '').toLowerCase()

export function size(bytes: number) {
  const mb = bytes / 1024 / 1024
  return mb >= 1 ? mb.toFixed(mb >= 10 ? 0 : 1) + ' MB' : Math.max(1, Math.round(bytes / 1024)) + ' KB'
}
/** The quiet line under a file's name. */
export function about(file: { name: string; bytes: number; kind?: FileKind; bad?: string }) {
  // Rounded up: a file a little over the limit does not read as the limit itself.
  if (file.bad) return (file.bytes ? (file.bytes < 1024 * 1024 ? size(file.bytes) : (Math.ceil(file.bytes / 1024 / 1024 * 10) / 10).toFixed(1) + ' MB') + ' · ' : '') + file.bad
  if (file.kind === 'raw') return size(file.bytes) + ' · passed on unread'
  return (file.kind === 'pdf' ? 'PDF' : names[ending(file.name)] ?? 'Text') + ' · ' + size(file.bytes)
}
export function look(name: string, unread = false) {
  const end = ending(name)
  return /^(zip|gz|tgz|xz|zst|bz2|7z|tar|rar)$/.test(end) ? 'archive' : /^(mov|mp4|webm|mkv|avi)$/.test(end) ? 'film' : unread ? 'file' : 'text'
}
export function counted(pictures = 0, files = 0) {
  return [pictures && pictures + (pictures === 1 ? ' picture' : ' pictures'), files && files + (files === 1 ? ' file' : ' files')]
    .filter(Boolean).join(' and ')
}
export const fileUrl = (id: string) => '/api/files/' + id

// Models take PNG, JPEG, GIF and WebP up to a size. The browser makes a copy of any other picture, and of a very large
// one; the agent has the file itself as well. A picture the browser cannot paint is left to the agent.
const EDGE = 2000
const WEIGHT = 3_500_000
async function copyForModel(file: Saved) {
  const image = new Image()
  image.src = fileUrl(file.id)
  await image.decode()
  const large = Math.max(image.naturalWidth, image.naturalHeight)
  const fits = /^image\/(png|jpeg|gif|webp)$/.test(file.mime) && file.bytes <= WEIGHT && large <= EDGE
  if (fits || !large) return
  const paint = (edge: number, type: string) => new Promise<Blob | null>(done => {
    const scale = Math.min(1, edge / large)
    const canvas = document.createElement('canvas')
    canvas.width = Math.max(1, Math.round(image.naturalWidth * scale))
    canvas.height = Math.max(1, Math.round(image.naturalHeight * scale))
    const context = canvas.getContext('2d')!
    if (type === 'image/jpeg') {
      context.fillStyle = '#fff'
      context.fillRect(0, 0, canvas.width, canvas.height)
    }
    context.drawImage(image, 0, 0, canvas.width, canvas.height)
    canvas.toBlob(done, type, .9)
  })
  let blob = await paint(EDGE, 'image/png')
  if (!blob || blob.size > WEIGHT) blob = await paint(EDGE, 'image/jpeg')
  if (blob && blob.size <= WEIGHT) await put(fileUrl(file.id) + '/view', blob)
}

async function put(url: string, body: Blob) {
  const response = await fetch(url, { method: 'PUT', body, headers: { 'Content-Type': 'application/octet-stream' } })
  if (!response.ok) {
    const data = await response.json().catch(() => null)
    throw new ApiError(response.status, data?.error ?? 'could not be added')
  }
  return response.json()
}

// Which box holds an item now. One can move while its upload is under way.
const holder = new Map<number, Attachments>()
const release = (item: Item) => { if (item.src?.startsWith('blob:')) URL.revokeObjectURL(item.src) }

let last = 0
export class Attachments {
  items = $state<Item[]>([])
  path = $state('')
  /** The typed path was not found, and the name that is nearly it. */
  missing = $state<{ near?: string }>()
  /** What was typed is being looked up. */
  looking = $state(false)
  /** Read out by a screen reader. */
  said = $state('')
  busy = $derived(this.items.some(i => !i.saved && !i.bad))
  ready = $derived(this.items.filter(i => !i.bad))
  ids = $derived(this.items.flatMap(i => i.saved ? [i.saved.id] : []))

  constructor(readonly project: string) {}

  private insert(items: Item[]) {
    const all = [...this.items, ...items]
    // Pictures first, each in the order they came.
    this.items = [...all.filter(i => i.picture), ...all.filter(i => !i.picture)]
    for (const item of items) holder.set(item.key, this)
  }
  // The array holds proxies: change the item it holds, not the one put in.
  private find(key: number) {
    return holder.get(key)?.items.find(i => i.key === key)
  }

  /** `redline`: a picture the person marked up, which can be attached to a spec once sent. */
  add(files: Iterable<File>, pasted = false, redline = false) {
    const items = [...files].map(file => {
      const time = new Date()
      const now = [time.getHours(), time.getMinutes()].map(n => String(n).padStart(2, '0')).join('.')
      // A screenshot from the clipboard has no name of its own.
      const name = pasted && /^image\.\w+$/.test(file.name) ? 'Pasted ' + now + '.' + ending(file.name) : file.name || 'File'
      const picture = pictures.test(name) || file.type.startsWith('image/')
      const bad = file.size > LIMIT ? 'over 25 MB' : undefined
      const item: Item = { key: ++last, name, bytes: file.size, picture: picture && !bad, bad,
        src: picture && !bad ? URL.createObjectURL(file) : undefined }
      return { item, file }
    })
    if (!items.length) return
    this.insert(items.map(i => i.item))
    const bad = items.find(i => i.item.bad)
    this.said = bad ? bad.item.name + ' is over 25 MB and was not added' : items.length + (items.length === 1 ? ' file added' : ' files added')
    for (const { item, file } of items) if (!item.bad) void this.upload(item.key, item.name, file, redline)
  }

  private async upload(key: number, name: string, file: File, redline: boolean) {
    try {
      const saved: Saved = await put('/api/projects/' + this.project + '/files?name=' + encodeURIComponent(name) + (redline ? '&redline=true' : ''), file)
      await this.settle(key, saved)
    } catch (e) {
      const item = this.find(key)
      if (!item) return
      item.bad = e instanceof ApiError && e.status === 413 ? 'over 25 MB' : e instanceof ApiError ? message(e) : 'not added, the connection dropped'
      item.picture = false
      this.said = name + ' was not added'
    }
  }

  private async settle(key: number, saved: Saved) {
    if (saved.kind === 'picture') await copyForModel(saved).catch(() => {})
    const item = this.find(key)
    if (item) {
      Object.assign(item, { saved, name: saved.name, bytes: saved.bytes, picture: saved.kind === 'picture' })
      item.src ??= fileUrl(saved.id)
    }
    // Taken back while it was on its way.
    else void this.forget(saved.id)
  }

  /** Add the file at `path` on the computer the agents work on. `quiet`: words that may only look like one. */
  async take(path = this.path, quiet = false) {
    path = path.trim()
    if (!path || this.looking) return false
    this.looking = !quiet
    this.missing = undefined
    try {
      const found = await api<Saved | { missing: true; near?: string }>('/projects/' + this.project + '/files/path', { path })
      if ('missing' in found) {
        if (!quiet) this.missing = { near: found.near }
        return false
      }
      const key = ++last
      this.insert([{ key, name: found.name, bytes: found.bytes, picture: found.kind === 'picture', src: fileUrl(found.id) }])
      if (!quiet) this.path = ''
      this.said = '1 file added'
      await this.settle(key, found)
      return true
    } catch (e) {
      if (quiet) return false
      const name = path.split('/').at(-1)!
      const large = e instanceof ApiError && e.status === 413
      this.insert([{ key: ++last, name, bytes: 0, picture: false, bad: large ? 'over 25 MB' : message(e) }])
      this.path = ''
      this.said = name + (large ? ' is over 25 MB and was not added' : ' was not added')
      return false
    } finally {
      this.looking = false
    }
  }

  async matches(path: string): Promise<Match[]> {
    return path.trim() ? api<Match[]>('/projects/' + this.project + '/files/suggest', { path }).catch(() => []) : []
  }

  remove(key: number) {
    const item = this.find(key)
    if (!item) return
    this.items = this.items.filter(i => i.key !== key)
    holder.delete(key)
    release(item)
    if (item.saved) void this.forget(item.saved.id)
    this.said = item.name + ' removed'
  }

  private forget(id: string) {
    return api('/files/' + id, null, undefined, 'DELETE').catch(() => {})
  }

  /** They went with their message. What was refused stays, with its reason, until the person removes it. */
  sent(ids: string[]) {
    const gone = (i: Item) => ids.includes(i.saved?.id ?? '')
    for (const item of this.items.filter(gone)) {
      holder.delete(item.key)
      release(item)
    }
    this.items = this.items.filter(i => !gone(i))
  }

  /** Take over what another place holds: a card opened over the message box, or its start. `keys`: only those. */
  from(other: Attachments, keys?: number[]) {
    const mine = (i: Item) => !keys || keys.includes(i.key)
    const items = other.items.filter(mine)
    other.items = other.items.filter(i => !mine(i))
    this.insert(items)
    if (keys) return
    other.path = ''
    other.missing = undefined
  }

  /** Every upload has ended. False when one of them failed just now. */
  async settled() {
    const bad = this.items.filter(i => i.bad).length
    while (this.busy || this.looking) await new Promise(done => setTimeout(done, 40))
    return this.items.filter(i => i.bad).length === bad
  }
}

// Kept beside the drafts while the page is open, by the same keys.
const kept = new Map<string, Attachments>()
export function attachments(key: string, project: string) {
  let found = kept.get(key)
  if (!found) kept.set(key, found = new Attachments(project))
  return found
}
export const holdsFiles = () => [...kept.values()].some(a => a.ready.length)
/** Drafts moved to a new scope: the same person in the same project. */
export function moveAttachments(from: string, to: string) {
  for (const [key, files] of [...kept]) {
    if (!key.startsWith(from)) continue
    kept.delete(key)
    if (files.items.length) kept.set(to + key.slice(from.length), files)
  }
}

/** Files dropped anywhere or pasted go to `to()`: the box, or the open quick start over it. */
export function intake(to: () => Attachments | undefined, dropping: (on: boolean) => void) {
  return () => {
    let over: ReturnType<typeof setTimeout> | undefined
    const files = (e: DragEvent) => !!e.dataTransfer?.types.includes('Files')
    const out = () => { clearTimeout(over); dropping(false) }
    const dragover = (e: DragEvent) => {
      if (e.defaultPrevented || !files(e)) return
      const target = to()
      if (!target) return
      e.preventDefault()
      e.dataTransfer!.dropEffect = 'copy'
      dropping(true)
      // Nothing tells that a drag left the window for good.
      clearTimeout(over)
      over = setTimeout(out, 160)
    }
    const drop = (e: DragEvent) => {
      if (e.defaultPrevented || !files(e)) return
      const target = to()
      if (!target) return
      e.preventDefault()
      out()
      target.add(e.dataTransfer!.files)
    }
    const paste = (e: ClipboardEvent) => {
      const target = e.defaultPrevented ? undefined : to()
      if (!target) return
      if (e.clipboardData?.files.length) {
        e.preventDefault()
        target.add(e.clipboardData.files, true)
        return
      }
      // A path pasted alone in the message is that file, when there is one.
      const text = e.clipboardData?.getData('text/plain').trim() ?? ''
      const field = e.target
      if (!(field instanceof HTMLTextAreaElement) || !/^(~?\/|file:\/\/\/)[^\r\n]+$/.test(text)) return
      void target.take(text, true).then(found => {
        const at = found ? field.value.lastIndexOf(text) : -1
        if (at < 0) return
        field.setRangeText('', at, at + text.length, 'end')
        field.dispatchEvent(new Event('input', { bubbles: true }))
      })
    }
    window.addEventListener('dragover', dragover)
    window.addEventListener('drop', drop)
    window.addEventListener('paste', paste)
    return () => {
      out()
      window.removeEventListener('dragover', dragover)
      window.removeEventListener('drop', drop)
      window.removeEventListener('paste', paste)
    }
  }
}
/** Words on their way into a message box, by its draft key: the box adds them to what is there. */
export const queued = $state<Record<string, string>>({})

/** Only the first file someone adds in this window says when files go. */
export const told = $state({ once: false })
