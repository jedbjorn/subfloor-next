<script lang="ts">
  import { onMount, tick, type Snippet } from 'svelte'
  import BookOpen from '@lucide/svelte/icons/book-open'
  import FileWarning from '@lucide/svelte/icons/file-warning'
  import Dialog from '../Dialog.svelte'
  import { api, ApiError, type Output } from '../api'
  import { workspace as ws } from '../workspace.svelte'
  import { profiles, styles, type Options, type Source } from './options'
  import { Button, Segmented, Status } from '../lib/ui'

  /** `inline` places the converter in a reading pane instead of a dialog. */
  let { title, source, record, outputs = [], close, tools, preview, footer, inline = false }: {
    title: string; source: Source; record?: string; outputs?: Output[]
    close: () => void; tools?: Snippet<[string | undefined]>; preview?: () => void; footer?: Snippet
    inline?: boolean
  } = $props()

  let frame = $state<HTMLIFrameElement>()
  let sandbox = $state(true)
  const options = $state<Options>({
    profile: ws.data!.preferences.converter_profile,
    style: ws.data!.preferences.converter_style,
  })
  let text = $state<string>()
  let error = $state('')
  /** The first place this Markdown converts differently from how it was written. */
  let problem = $state('')
  let lease: string | undefined
  let unmount: (() => void) | undefined
  let closed = false
  let departed = false

  function release() {
    if (!lease) return
    const id = lease
    lease = undefined
    // Host expiry and restart cover a lost connection or a killed process.
    void fetch('/api/markdown/views/' + encodeURIComponent(id) + '/close', {
      keepalive: true, method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}',
    }).catch(() => {})
  }

  onMount(() => {
    const leave = () => { departed = true; release() }
    window.addEventListener('pagehide', leave)
    void load()
    return () => {
      closed = true
      window.removeEventListener('pagehide', leave)
      release()
      unmount?.()
    }
  })

  async function load() {
    try {
      // Use the initial empty document. A srcdoc navigation can be blocked
      // by the native client's origin checks. Only the parent runs JS.
      let doc = frame?.contentDocument
      if (!doc?.body) throw new Error()
      // WebKitGTK also disables parent-owned event listeners in a sandbox
      // without allow-scripts. Test on a blank frame before fetching anything.
      // Only in that case, use a fresh blank frame with the same strict CSP.
      let receivesEvents = false
      doc.addEventListener('probe', () => { receivesEvents = true }, { once: true })
      doc.dispatchEvent(new Event('probe'))
      if (!receivesEvents) {
        sandbox = false
        await tick()
        if (closed) return
        doc = frame?.contentDocument
        if (!doc?.body) throw new Error()
      }
      const csp = doc.createElement('meta')
      csp.httpEquiv = 'Content-Security-Policy'
      // Some themes use bundled data: background illustrations.
      csp.content = "default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'"
      doc.head.append(csp)
      doc.documentElement.lang = 'en'
      // Don't abort a pending handoff. Even if the dialog has been dismissed,
      // collect its ID and release that file as soon as the response arrives.
      const view = await api<{ id: string; text: string }>('/markdown/views', source)
      lease = view.id
      if (closed) return release()
      if (departed) release()
      const { show } = await import('./mount')
      if (closed) return
      const shown = show(doc, options, view.text, title, outputs, close, id => ws.navigate({ output: id }))
      unmount = shown.unmount
      problem = shown.problems[0] ?? ''
      text = view.text
    } catch (e) {
      release()
      error = e instanceof ApiError ? e.message : 'Could not display this file. Try the quick preview or download the Markdown.'
    }
  }
</script>

{#snippet view()}
  <div class={['converter', { inline }]}>
    {#if record}<p class="record-label small">{record}</p>{/if}
    <div class="tools row">
      {#if !record}<h3 class="row"><BookOpen size={17} class="accent"/> MD Converter</h3>{/if}
      <Segmented label="Converter profile">
        {#each profiles as item}
          <button aria-pressed={options.profile === item.id} onclick={() => options.profile = item.id}>{item.label}</button>
        {/each}
      </Segmented>
      <select class="control" aria-label="Converter style" bind:value={options.style}>
        {#each styles as item}<option value={item.id}>{item.label}</option>{/each}
      </select>
    </div>
    {#if error}
      <div class="empty" role="alert">
        <FileWarning size={28}/>
        <h2>MD Converter couldn’t open this file</h2>
        <p>{error}</p>
        <Button onclick={preview ?? close}>Back to preview</Button>
      </div>
    {:else}
      {#if text === undefined}<div class="empty" role="status">Opening in MD Converter…</div>{/if}
      {#if problem}<p class="problem small" role="note"><Status state="warning" label={problem} size="dense" written/></p>{/if}
      {#key sandbox}
        <iframe title="MD Converter" sandbox={sandbox ? 'allow-same-origin' : undefined} bind:this={frame}
          class={{loading: text === undefined}}></iframe>
      {/key}
    {/if}
  </div>
{/snippet}

{#if inline}
  {@render view()}
{:else}
<Dialog title={record ? 'MD Converter' : title} {close} {footer} large>
  {#snippet actions()}
    {@render tools?.(text)}
  {/snippet}
  {@render view()}
</Dialog>
{/if}

<style>
  .converter { display: flex; flex-direction: column; height: 100% }
  .inline { flex: 1; min-height: 0 }
  .inline .tools { padding-inline: var(--gutter) }
  .record-label { flex: none; overflow-wrap: anywhere; padding: 8px 18px 0; max-height: 30dvh; overflow-y: auto }
  .tools { flex: none; padding: 8px 18px; border-bottom: 1px solid var(--line); background: var(--bg) }
  h3 { margin-right: auto; font-size: 13px; font-weight: 500; color: var(--soft) }
  select { width: auto; min-width: 130px }
  .problem { flex: none; padding: 7px 18px; border-bottom: 1px solid var(--line); background: var(--amber-wash) }
  iframe { flex: 1; min-height: 0; width: 100%; border: 0 }
  iframe.loading { visibility: hidden; flex: 0 }
  @media (max-width: 540px) {
    h3 { display: none }
    .tools { padding: 6px 12px; justify-content: space-between }
    select { min-width: 0; flex: 1; max-width: 146px }
  }
</style>
