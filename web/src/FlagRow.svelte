<script lang="ts">
  import type { Snippet } from 'svelte'
  import FlagIcon from '@lucide/svelte/icons/flag'
  import QuestionIcon from '@lucide/svelte/icons/message-circle-question-mark'
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw'
  import Check from '@lucide/svelte/icons/check'
  import { featureLabel, reference } from './references'
  import Markdown from './Markdown.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { featureFor, openFeature } from './planView'
  import { timestamp } from './api'
  import { priorities, type Flag } from './planning'
  import { flagWords, roleName, type Question } from './questions'
  import { Button, Card, RoleCode, Status } from './lib/ui'

  // One flag of the list. `actions` come before Edit and Resolve; `children` take the place of its text.
  let { flag, busy = false, asked, toggle, actions, children }: {
    flag: Flag
    busy?: boolean
    /** An agent's question that was put off. */
    asked?: Question
    /** Close it, or open it again. */
    toggle: () => void
    actions?: Snippet
    children?: Snippet
  } = $props()
  let feature = $derived(featureFor(flag.feature_id))
  let text = $derived(asked ? flagWords(flag.body, asked) : flag.body)
  const open = () => ws.navigate({ flag: flag.id })
</script>

<Card as="article" pad>
  <div class="row">
    {#if asked}<QuestionIcon size={16} class="dim"/>{:else}<FlagIcon size={16} class={flag.resolved ? 'dim' : 'warn'}/>{/if}
    <button class="grow name" onclick={open}>{reference(flag, 'Flag')}</button>
  </div>
  {#if children}{@render children()}{:else if text}<Markdown {text}/>{/if}
  <div class="row wrap small dim">
    {#if flag.reported}<Status state="review" label={flag.reported === 'fixed' ? 'Reported fixed' : 'Reported duplicate'} size="dense" live={false} written/>{/if}
    {#if flag.priority !== 'medium'}<strong class={flag.priority}>{priorities[flag.priority]}</strong>{/if}
    <time title={timestamp(flag.updated_at,true)}>{timestamp(flag.updated_at)}</time>
    {#if asked}<RoleCode live code={roleName(asked.role)}/>{:else if flag.changed_by}<span class="truncate">{flag.changed_by}</span>{/if}
    {#if feature}<button class="link feature" onclick={() => openFeature(feature.id)}>{featureLabel(feature)}</button>{/if}
    <span class="grow"></span>
    <span class="row">
      {@render actions?.()}
      <button class="link" onclick={open}>Edit</button>
      <Button size="sm" disabled={busy} onclick={toggle}>
        {#if flag.resolved}<RotateCcw size={14}/> Reopen{:else}<Check size={14}/> Resolve{/if}
      </Button>
    </span>
  </div>
</Card>

<style>
  .name { text-align: left; justify-content: flex-start; font-weight: 580 }
  .name:hover { color: var(--accent) }
  .high { color: var(--text) }
  .low { font-weight: 500 }
  .feature { white-space: normal; text-align: left; max-width: 100%; justify-content: flex-start }
  @media (max-width: 540px) {
    .feature { flex-basis: 100%; order: -1 }
  }
</style>
