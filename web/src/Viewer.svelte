<script lang="ts">
  import { untrack } from 'svelte'
  import { MediaQuery } from 'svelte/reactivity'
  import Eye from '@lucide/svelte/icons/eye'
  import Maximize from '@lucide/svelte/icons/maximize'
  import ZoomIn from '@lucide/svelte/icons/zoom-in'
  import ZoomOut from '@lucide/svelte/icons/zoom-out'
  import Download from '@lucide/svelte/icons/download'
  import FileWarning from '@lucide/svelte/icons/file-warning'
  import MarkdownReader from './MarkdownReader.svelte'
  import InstructionText from './InstructionText.svelte'
  import SaveToDocs from './SaveToDocs.svelte'
  import OpenConverter from './converter/OpenConverter.svelte'
  import Converter from './converter/Converter.svelte'
  import type { Output } from './api'
  import { unavailable } from './output'
  import { instructionFile } from './instructions'
  import OutputRetention from './OutputRetention.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { compact } from './viewport.svelte'
  import MarkupTools from './MarkupTools.svelte'
  import MarkupStage from './MarkupStage.svelte'
  import { Markup } from './markup.svelte'
  import { Button, Dialog, Empty } from './lib/ui'

  let { output }: { output?: Output } = $props()
  let error = $state('')
  let ready = $state(false)
  let text = $state('')
  let zoom = $state(1)
  // Markdown always opens in MD Converter, except instructions an agent reads from disk.
  let instructions = $derived(output?.kind === 'markdown' && instructionFile(output.name))
  let converter = $state(untrack(() => output?.kind === 'markdown' && !instructions))
  let expired = $derived(output && unavailable(output))
  // Marking up is for a mouse or a pen on a wide screen.
  const touch = new MediaQuery('(hover: none) and (pointer: coarse)')
  const markup = new Markup()
  let marking = $derived(!!output && output.kind === 'image' && ready && !expired && !error && !!ws.thread && !compact.current && !touch.current)
  function close() { ws.closeOutput() }
  // Back in the chat the picture belongs to, where it now waits in the message box.
  function added() {
    const route = ws.route
    if (route.tab === 'Chats' && !route.review && !route.research && !route.ops && !route.global) close()
    else ws.openThread(ws.thread!.id)
  }
  function failed() { error = 'This output is unavailable or cannot be displayed.' }

  $effect(() => {
    const item = untrack(() => output)
    if (converter || ready || !item || expired) return
    const controller = new AbortController()
    fetch(item.url, { method: item.kind === 'markdown' ? 'GET' : 'HEAD', signal: controller.signal })
      .then(async response => {
        if (response.status === 410) { error = 'This output has expired.'; void ws.refresh() }
        else if (!response.ok) failed()
        else {
          if (item.kind === 'markdown') text = await response.text()
          // A supported attachment remains downloadable even if the device
          // cannot render its preview (for example, a missing video codec).
          ready = true
        }
      }).catch(() => { if (!controller.signal.aborted) failed() })
    return () => controller.abort()
  })
</script>

{#snippet footer()}
  {#if output && !expired && (converter || ready)}
    <OutputRetention file={output} viewer/>
  {/if}
{/snippet}

{#if converter && output?.kind === 'markdown' && !expired}
  <Converter title={output.name} source={{ output_id: output.id }} outputs={ws.outputGroup}
    {close} {footer} preview={() => converter = false}>
    {#snippet tools(markdown)}
      {#if output}
        <button class="icon" title="Quick preview" aria-label="Quick preview" onclick={() => converter = false}><Eye size={17}/></button>
        {#if markdown !== undefined}<SaveToDocs text={markdown} title={output.name.replace(/\.(md|markdown)$/i, '')}/>{/if}
        <a class="icon" title="Download" aria-label="Download output" href={output.url} download={output.name}><Download size={17}/></a>
      {/if}
    {/snippet}
  </Converter>
{:else}
  <Dialog title={output?.name ?? 'Output unavailable'} {close} {footer} large middle={marking ? tools : undefined}>
    {#snippet actions()}
      {#if ready && output && !expired}
        {#if output.kind === 'image' && !error}
          <button class="icon" title="Zoom out" aria-label="Zoom out" disabled={zoom <= .5} onclick={() => zoom -= .25}><ZoomOut size={17}/></button>
          <button class="icon" title="Fit image" aria-label="Fit image" onclick={() => zoom = 1}><Maximize size={16}/></button>
          <button class="icon" title="Zoom in" aria-label="Zoom in" disabled={zoom >= 5} onclick={() => zoom += .25}><ZoomIn size={17}/></button>
        {/if}
        {#if output.kind === 'markdown' && !instructions}
          <OpenConverter onclick={() => converter = true}/>
          <SaveToDocs {text} title={output.name.replace(/\.(md|markdown)$/i, '')}/>
        {/if}
        <a class="icon" title="Download" aria-label="Download output" href={output.url} download={output.name}><Download size={17}/></a>
      {/if}
    {/snippet}
    {#if !output || expired || error}
      <Empty>
        <FileWarning size={30}/>
        <h2>{output?.moved_to ? 'This file was moved to ' + output.moved_to : expired ? output?.evidence ? 'This file was deleted.' : 'This output has expired.' : ready ? 'Preview unavailable' : error || 'This output is unavailable.'}</h2>
        {#if ready && !expired}<p class="dim">Use Download above to save the file.</p>{/if}
        <Button onclick={close}>{ws.route.outputs ? 'Back to outputs' : 'Back to chat'}</Button>
      </Empty>
    {:else if !ready}
      <Empty>Loading {output.name}…</Empty>
    {:else if marking}
      <MarkupStage {markup} src={output.url} name={output.name} {zoom} onerror={failed} done={added}/>
    {:else if output.kind === 'image'}
      <div class="image">
        <img src={output.url} alt={output.name} onerror={failed} style:width={zoom * 100 + '%'} style:height={zoom * 100 + '%'}/>
      </div>
    {:else if output.kind === 'video'}
      <!-- svelte-ignore a11y_media_has_caption (recording supplied by the project) -->
      <video src={output.url} preload="metadata" controls playsinline onerror={failed}></video>
    {:else if output.kind === 'deck'}
      <iframe src={output.url} title={output.name} sandbox="allow-scripts" allowfullscreen></iframe>
    {:else if output.kind === 'archive'}
      <a class="link instructions" href={output.url} download={output.name}>Download {output.name}</a>
    {:else if instructions}
      <div class="instructions"><InstructionText {text}/></div>
    {:else}
      <MarkdownReader {text} outputs={ws.outputGroup}/>
    {/if}
  </Dialog>
{/if}

{#snippet tools()}<MarkupTools {markup}/>{/snippet}

<style>
  video, iframe, .image { display: block; width: 100%; height: 100%; border: 0 }
  .image { overflow: auto; display: flex }
  img { object-fit: contain; margin: auto; flex: none }
  .instructions { padding: var(--gutter) }
</style>
