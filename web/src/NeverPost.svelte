<script lang="ts">
  import HelpLink from './HelpLink.svelte'
  import X from '@lucide/svelte/icons/x'
  import { api, message } from './api'
  import { Button, Field } from './lib/ui'
  import { workspace as ws } from './workspace.svelte'

  // The words this project's admins never want on GitHub, each with what to
  // write instead. Only admins get here, and only they can read the list.
  type Word = { word: string; stand_in: string | null }
  const path = '/projects/' + ws.project!.id + '/github/words'
  let words = $state.raw<Word[]>()
  let word = $state('')
  let standIn = $state('')
  let busy = $state(false)
  let error = $state('')

  $effect(() => {
    ws.here()
    if (busy) return
    const controller = new AbortController()
    api<{ words: Word[] }>(path, undefined, controller.signal)
      .then(found => { if (!controller.signal.aborted) words = found.words })
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  async function save(next: Word[]) {
    if (busy) return false
    busy = true
    error = ''
    try {
      words = (await api<{ words: Word[] }>(path, { words: next })).words
      return true
    } catch (e) {
      error = message(e)
      return false
    } finally { busy = false }
  }
  async function add(e: SubmitEvent) {
    e.preventDefault()
    const added = { word: word.trim(), stand_in: standIn.trim() || null }
    if (added.word && await save([...words!.filter(w => w.word !== added.word), added])) word = standIn = ''
  }
</script>

<section class="fields" aria-label="Never post">
  <h3>Never post</h3>
  <p>Add words to replace before they reach a public repository. <HelpLink page="delivery" section="private-details" label="What Subfloor replaces"/></p>
  {#if words}
    {#if words.length}
      <ul>
        {#each words as item (item.word)}
          <li class="row">
            <div class="grow"><bdi>{item.word}</bdi> <small class="dim">→ {item.stand_in ?? 'example'}</small></div>
            <button class="icon" aria-label={'Remove ' + item.word} title="Remove" disabled={busy || ws.stale}
              onclick={() => save(words!.filter(w => w !== item))}><X size={15}/></button>
          </li>
        {/each}
      </ul>
    {/if}
    <form onsubmit={add}>
      <Field label="Word"><input bind:value={word} autocomplete="off" spellcheck="false" disabled={busy}/></Field>
      <Field label="Write instead"><input bind:value={standIn} placeholder="example" autocomplete="off" spellcheck="false" disabled={busy}/></Field>
      <Button type="submit" disabled={busy || ws.stale || !word.trim()}>Add word</Button>
    </form>
  {/if}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
</section>

<style>
  .fields { font-size: 13px; gap: 12px; color: var(--soft) }
  h3 { color: var(--ink) }
  ul { list-style: none; margin: 0; padding: 0 }
  li { padding: 4px 0; border-top: 1px solid var(--line) }
  li button { min-height: 32px }
  bdi { color: var(--ink); overflow-wrap: anywhere }
  form { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)) auto; align-items: end; gap: 12px }
  @media (max-width: 600px) { form { grid-template-columns: minmax(0, 1fr) } }
</style>
