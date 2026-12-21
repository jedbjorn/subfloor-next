<script lang="ts">
  import Split from '@lucide/svelte/icons/split'
  import GitBranch from '@lucide/svelte/icons/git-branch'
  import { api, message, type Run } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { childStreams } from './planView'
  import { streamLabel } from './references'
  import type { SplitProposal, Stream } from './planning'
  import StreamEditor from './StreamEditor.svelte'
  import { Button } from './lib/ui'

  type Preview = { stream_id: string; number: number | null; stale: boolean; children: SplitProposal['children'] | null }
  let { run, source }: { run: Run; source: NonNullable<Run['stream_split']> } = $props()
  let draft = $state.raw<{ parent: Stream; proposal: SplitProposal }>()
  let busy = $state(false)
  let error = $state('')
  let stream = $derived(ws.plan.streams.find(s => s.id === source.stream_id))

  async function preview() {
    if (busy || !stream || ws.stale || ws.project!.mode !== 'team') return
    const parent = stream
    const cards = ws.plan.features.filter(f => f.stream_id === parent.id)
    busy = true
    error = ''
    try {
      const result = await api<Preview>('/projects/' + ws.project!.id + '/stream-splits/' + run.id)
      const remaining = new Set(cards.map(f => f.id))
      if (result.stale || result.stream_id !== parent.id || result.number !== parent.number || !result.children ||
        result.children.some(child => child.features.some(id => !remaining.delete(id))) || remaining.size) {
        throw new Error('This proposal is out of date. Open the stream to see its current features.')
      }
      draft = { parent, proposal: { run: run.id, cards, children: result.children } }
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

{#if source.proposed && run.status === 'complete' && stream && ws.project!.mode === 'team'}
  {#if childStreams(stream.id).length}
    <span class="small dim">Already split</span>
  {:else}
    <Button size="sm" disabled={busy || ws.stale} onclick={preview}>
      <Split size={14}/>{busy ? 'Opening…' : 'Preview split'}
    </Button>
  {/if}
{:else if run.status === 'complete'}
  <span class="small dim">No split draft</span>
{/if}
{#if stream}
  <button class="link" onclick={() => ws.navigate({ tab: 'Roadmap', stream: source.stream_id })}>
    <GitBranch size={14}/>{streamLabel(source)}
  </button>
{:else}
  <span class="small dim">{streamLabel(source)} · Unavailable</span>
{/if}
{#if error}<p class="warn small" role="alert">{error}</p>{/if}
{#if draft}
  <StreamEditor parent={draft.parent} proposal={draft.proposal} close={() => draft = undefined}/>
{/if}

<style>
  .link, .small { max-width: 100%; text-align: left; white-space: normal; overflow-wrap: anywhere }
</style>
