<script lang="ts">
  import { describeLead, type LeadRequest } from './models.svelte'
  import { nextLead } from './nextLead.svelte'
  import { modelLine, whyPassed } from './nextModel'

  // The model a prepared request would run on now, with its reason on hover.
  let { request, configured = !!request.provider }: { request: LeadRequest; configured?: boolean } = $props()
  const answer = nextLead(() => ({ primary: request.expected, fallback: request.expected_fallback }))
  let next = $derived(answer.value)
  let title = $derived([next?.lead && describeLead(next.lead), next?.stopped, ...next?.passed.map(p => whyPassed(p)) ?? []].filter(Boolean).join(' · '))
</script>

<span {title}>{#if next}{next.lead ? modelLine(next.lead) : 'No model can run now'} | {configured ? 'Configured' : 'Default'}{:else}…{/if}</span>
