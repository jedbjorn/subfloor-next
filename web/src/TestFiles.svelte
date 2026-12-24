<script lang="ts">
  import ChevronDown from '@lucide/svelte/icons/chevron-down'
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import Download from '@lucide/svelte/icons/download'
  import FileIcon from '@lucide/svelte/icons/file'
  import FilePlus from '@lucide/svelte/icons/file-plus'
  import FileUp from '@lucide/svelte/icons/file-up'
  import FolderPlus from '@lucide/svelte/icons/folder-plus'
  import StickyNote from '@lucide/svelte/icons/sticky-note'
  import Trash2 from '@lucide/svelte/icons/trash-2'
  import { SvelteSet } from 'svelte/reactivity'
  import AdminNav from './AdminNav.svelte'
  import { api, message, timestamp } from './api'
  import Dialog from './Dialog.svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Card, Field } from './lib/ui'

  // The inputs a project's tests need that stay outside Git. Admins see them here;
  // members and agents reach them with `sf` and `sc`.
  type Item = { path: string; size: number; added_at: string; by: string | null }
  type Listing = { files: Item[]; notes: Record<string, string>; count: number; bytes: number; admin: boolean }
  type Node = { name: string; path: string; size: number; count: number; file?: Item; below: Map<string, Node> }
  type Row = { node: Node; depth: number; open: boolean }
  type Upload = { path: string; file: File }
  type Report = { added: number; same: number; replaced: number; refused: string[]; differs: Upload[] }

  let project = $derived(ws.project!)
  let base = $derived('/projects/' + project.id + '/test-files')
  let data = $state.raw<Listing>()
  let error = $state('')
  let query = $state('')
  let closed = new SvelteSet<string>()
  let progress = $state('')
  let report = $state.raw<Report>()
  let noting = $state.raw<Node>()
  let note = $state('')
  let removing = $state.raw<Node>()
  let replacing = $state.raw<{ path: string; file: File }>()
  let busy = $state(false)
  let into = ''
  let target = ''
  let filesInput: HTMLInputElement
  let folderInput: HTMLInputElement
  let replaceInput: HTMLInputElement

  function size(bytes: number) {
    if (bytes >= 1 << 30) return (bytes / (1 << 30)).toFixed(1) + ' GB'
    if (bytes >= 1 << 20) return (bytes / (1 << 20)).toFixed(bytes >= 10 << 20 ? 0 : 1) + ' MB'
    return bytes >= 1024 ? Math.round(bytes / 1024) + ' KB' : bytes + ' B'
  }
  const files = (count: number) => count + (count === 1 ? ' file' : ' files')

  async function load(signal?: AbortSignal) {
    data = await api<Listing>(base, undefined, signal)
  }
  $effect(() => {
    ws.receivedAt
    const controller = new AbortController()
    load(controller.signal).catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  let rows = $derived.by(() => {
    const top: Node = { name: '', path: '', size: 0, count: 0, below: new Map() }
    const term = query.trim().toLowerCase()
    for (const item of data?.files ?? []) {
      const parts = item.path.split('/')
      if (term && !item.path.toLowerCase().includes(term) && !parts.some((_, at) =>
        data!.notes[parts.slice(0, at + 1).join('/')]?.toLowerCase().includes(term))) continue
      let at = top
      parts.forEach((name, index) => {
        let next = at.below.get(name)
        if (!next) {
          next = { name, path: parts.slice(0, index + 1).join('/'), size: 0, count: 0, below: new Map() }
          at.below.set(name, next)
        }
        next.size += item.size
        next.count += 1
        if (index === parts.length - 1) next.file = item
        at = next
      })
    }
    const found: Row[] = []
    const walk = (node: Node, depth: number) => {
      const entries = [...node.below.values()].sort((a, b) =>
        Number(!!a.file) - Number(!!b.file) || a.name.localeCompare(b.name))
      for (const next of entries) {
        const open = !next.file && (!!term || !closed.has(next.path))
        found.push({ node: next, depth, open })
        if (open) walk(next, depth + 1)
      }
    }
    walk(top, 0)
    return found
  })

  function pick(input: HTMLInputElement, folder: string) {
    into = folder
    input.click()
  }
  async function put(upload: Upload, replace: boolean) {
    const response = await fetch('/api' + base + '?path=' + encodeURIComponent(upload.path) + (replace ? '&replace=true' : ''), {
      method: 'PUT', body: upload.file, headers: { 'Content-Type': 'application/octet-stream' },
    })
    const reply = await response.json().catch(() => null)
    return response.ok
      ? { outcome: reply.outcome as 'added' | 'same' | 'replaced' }
      : { reason: (reply?.error ?? 'The file could not be added.') as string }
  }
  // One after another: a large set is bytes, not requests.
  async function send(uploads: Upload[], replace = false) {
    if (busy || !uploads.length) return
    busy = true
    error = ''
    report = undefined
    const done: Report = { added: 0, same: 0, replaced: 0, refused: [], differs: [] }
    try {
      for (const [at, upload] of uploads.entries()) {
        progress = 'Adding ' + (at + 1) + ' of ' + uploads.length + ': ' + upload.path
        const result = await put(upload, replace)
        if (result.outcome) done[result.outcome] += 1
        else if (!replace && result.reason.includes('other content')) done.differs.push(upload)
        else done.refused.push(result.reason)
      }
    } catch (e) {
      error = 'The upload was cut off. Add the files again: what arrived is skipped. ' + message(e)
    } finally {
      progress = ''
      busy = false
      report = done
      await load().catch(() => {})
    }
  }
  function chosen(event: Event) {
    const input = event.currentTarget as HTMLInputElement
    const picked = [...input.files ?? []]
    input.value = ''
    const prefix = into ? into + '/' : ''
    void send(picked.map(file => ({ path: prefix + (file.webkitRelativePath || file.name), file })))
  }
  function choseReplacement(event: Event) {
    const input = event.currentTarget as HTMLInputElement
    const file = input.files?.[0]
    input.value = ''
    if (file) replacing = { path: target, file }
  }
  async function confirmed(action: () => Promise<unknown>, then: () => void) {
    if (busy) return
    busy = true
    error = ''
    try {
      await action()
      then()
      await load().catch(() => {})
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
  function saveNote(event: SubmitEvent) {
    event.preventDefault()
    const path = noting!.path
    void confirmed(() => api(base + '/note', { path, note }), () => noting = undefined)
  }
  function remove(node: Node) {
    void confirmed(() => api(base + '?path=' + encodeURIComponent(node.path), {}, undefined, 'DELETE'),
      () => removing = undefined)
  }
  const toggle = (path: string) => closed.has(path) ? closed.delete(path) : closed.add(path)
</script>

<WorkspacePage title="Project admin" search="Search test files" bind:query>
  {#snippet actions()}
    {#if project.role === 'admin'}
      <Button disabled={busy} onclick={() => pick(folderInput, '')}><FolderPlus size={14}/> Add folder</Button>
      <Button variant="primary" disabled={busy} onclick={() => pick(filesInput, '')}><FilePlus size={14}/> Add files</Button>
    {/if}
  {/snippet}
  <AdminNav/>
  <p class="page-note">Test files: inputs {project.name}’s tests need that stay outside Git. Checks and agents read them in <code>SF_TEST_FILES</code>.</p>
  <input class="hidden" type="file" multiple bind:this={filesInput} onchange={chosen} aria-label="Files to add"/>
  <input class="hidden" type="file" webkitdirectory bind:this={folderInput} onchange={chosen} aria-label="Folder to add"/>
  <input class="hidden" type="file" bind:this={replaceInput} onchange={choseReplacement} aria-label="Replacement file"/>
  {#if project.role !== 'admin'}
    <p class="alert" role="alert">Project admin access is required.</p>
  {:else}
    {#if error && !noting && !removing && !replacing}<p class="alert" role="alert">{error}</p>{/if}
    {#if progress}<p class="small progress" role="status">{progress}</p>{/if}
    {#if report}
      {const done = $derived(report)}
      <div class="small report" role="status">
        <span>Added {done.added}{done.replaced ? ', replaced ' + done.replaced : ''}{done.same ? ', already there ' + done.same : ''}.</span>
        {#each done.refused as reason}<span class="bad">{reason}</span>{/each}
        {#if done.differs.length}
          <span>{files(done.differs.length)} {done.differs.length === 1 ? 'differs' : 'differ'} from what is there: {done.differs.map(d => d.path).join(', ')}</span>
          <div><Button size="sm" disabled={busy} onclick={() => send(done.differs, true)}>Replace</Button></div>
        {/if}
      </div>
    {/if}
    {#if !data}
      <p class="dim" role="status">Reading test files…</p>
    {:else if !data.count}
      <div class="empty">
        <h2>No test files</h2>
        <p>Add the files a test needs that do not belong in Git, such as Revit families or large samples.</p>
      </div>
    {:else}
      <p class="small dim total">{files(data.count)} · {size(data.bytes)}</p>
      <Card>
        <ul>
          {#each rows as { node, depth, open } (node.path)}
            <li style:--depth={depth} aria-label={node.path}>
              <div class="what">
                {#if node.file}
                  <span class="lead"><FileIcon size={15}/></span>
                {:else}
                  <button class="lead" aria-expanded={open} aria-label={(open ? 'Close ' : 'Open ') + node.path} onclick={() => toggle(node.path)}>
                    {#if open}<ChevronDown size={15}/>{:else}<ChevronRight size={15}/>{/if}
                  </button>
                {/if}
                <div class="text">
                  <span class="name">{node.name}{node.file ? '' : '/'}</span>
                  <span class="about">
                    {size(node.size)}
                    {#if node.file}
                      {#if node.file.by} · {node.file.by}{/if}
                      · <time title={timestamp(node.file.added_at, true)}>{timestamp(node.file.added_at)}</time>
                    {:else} · {files(node.count)}{/if}
                  </span>
                  {#if data.notes[node.path]}<span class="note">{data.notes[node.path]}</span>{/if}
                </div>
              </div>
              <div class="tools">
                {#if node.file}
                  <a class="icon" href={'/api' + base + '/content?path=' + encodeURIComponent(node.path)} download={node.name}
                    aria-label={'Download ' + node.path} title="Download"><Download size={15}/></a>
                  <button class="icon" disabled={busy} aria-label={'Replace ' + node.path} title="Replace"
                    onclick={() => { target = node.path; replaceInput.click() }}><FileUp size={15}/></button>
                {:else}
                  <button class="icon" disabled={busy} aria-label={'Add files to ' + node.path} title="Add files here"
                    onclick={() => pick(filesInput, node.path)}><FilePlus size={15}/></button>
                {/if}
                <button class="icon" aria-label={'Note on ' + node.path} title="Note"
                  onclick={() => { error = ''; note = data!.notes[node.path] ?? ''; noting = node }}><StickyNote size={15}/></button>
                <button class="icon" aria-label={'Remove ' + node.path} title="Remove"
                  onclick={() => { error = ''; removing = node }}><Trash2 size={15}/></button>
              </div>
            </li>
          {:else}
            <li class="dim">No test files match.</li>
          {/each}
        </ul>
      </Card>
    {/if}
  {/if}
</WorkspacePage>

{#if noting}
  {const node = $derived(noting)}
  <Dialog title={'Note on ' + node.name} close={() => noting = undefined}>
    <form class="fields" onsubmit={saveNote}>
      <Field label="Note" hint="What it is, or which test needs it. Leave empty to remove the note.">
        <textarea data-focus rows="4" maxlength="500" bind:value={note}></textarea>
      </Field>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button type="button" onclick={() => noting = undefined}>Cancel</Button>
        <Button variant="primary" type="submit" disabled={busy}>Save note</Button>
      </div>
    </form>
  </Dialog>
{/if}

{#if removing}
  {const node = $derived(removing)}
  <Dialog title={node.file ? 'Remove this test file?' : 'Remove this folder?'} close={() => removing = undefined}>
    <div class="fields">
      <p class="body">{node.path}{node.file ? '' : '/ · ' + files(node.count)} · {size(node.size)}</p>
      <p class="small dim">Removed here and from every machine that has it. There is no copy to bring back.</p>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button data-focus onclick={() => removing = undefined}>Cancel</Button>
        <Button variant="danger" disabled={busy} onclick={() => remove(node)}>Remove</Button>
      </div>
    </div>
  </Dialog>
{/if}

{#if replacing}
  {const upload = $derived(replacing)}
  <Dialog title="Replace this test file?" close={() => replacing = undefined}>
    <div class="fields">
      <p class="body">{upload.path}</p>
      <p class="small dim">Replaced with {upload.file.name} ({size(upload.file.size)}). The old content is not kept.</p>
      <div class="actions">
        <Button data-focus onclick={() => replacing = undefined}>Cancel</Button>
        <Button variant="danger" disabled={busy} onclick={() => { replacing = undefined; void send([upload], true) }}>Replace</Button>
      </div>
    </div>
  </Dialog>
{/if}

<style>
  .hidden { display: none }
  .total { margin: 0 0 8px }
  .progress, .report { margin: 0 0 var(--section-gap); overflow-wrap: anywhere }
  .report { display: grid; gap: 6px; justify-items: start }
  ul { margin: 0; padding: 4px 0; list-style: none }
  li {
    display: flex; align-items: center; gap: 10px; min-height: 42px;
    padding: 6px 12px 6px calc(12px + var(--depth, 0) * 20px);
  }
  li + li { border-top: 1px solid var(--line) }
  .what { flex: 1; min-width: 0; display: flex; align-items: flex-start; gap: 8px }
  .lead { flex: none; display: flex; align-items: center; justify-content: center; width: 24px; height: 20px; color: var(--faint); background: none; border: 0; padding: 0 }
  button.lead { cursor: pointer; border-radius: 6px }
  button.lead:hover { color: var(--ink); background: var(--hover) }
  .text { min-width: 0; display: grid; grid-template-columns: minmax(0,1fr); gap: 2px }
  .name { font-size: 13.5px; font-weight: 520; overflow-wrap: anywhere }
  .about, .note { font-size: 12px; color: var(--dim); overflow-wrap: anywhere }
  .note { color: var(--ink); white-space: pre-wrap }
  .tools { flex: none; display: flex; gap: 2px }
  a.icon { display: inline-flex; align-items: center; justify-content: center; height: 34px }
  @media (max-width: 700px) {
    li { flex-wrap: wrap; row-gap: 2px; padding-left: calc(8px + var(--depth, 0) * 14px) }
    .what { flex-basis: 100% }
    .tools { margin-left: auto }
  }
</style>
