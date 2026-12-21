<script lang="ts">
  import { api, message, type Invitation } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Card } from './lib/ui'
  let { close }: { close?: () => void } = $props()
  let error = $state('')
  let busy = $state(false)
  let declined = $state<string[]>([])

  async function reply(invite: Invitation, action: 'join' | 'decline') {
    error = ''
    busy = true
    try {
      const result = await api<{ project_id?: string }>('/invitations/' + invite.id, { action })
      if (result.project_id) {
        close?.()
        ws.switchProject(result.project_id)
      } else {
        declined = [...declined, invite.id]
        if (ws.project) await ws.refresh()
      }
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<div class="invitations">
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#each ws.data!.invitations.filter(i => !declined.includes(i.id)) as invite (invite.id)}
    <Card pad>
      <h2>{invite.name}</h2>
      <p class="dim">{invite.invited_by} invited you to join as {invite.role === 'admin' ? 'a project admin' : 'a user'}.</p>
      <div class="actions">
        <Button disabled={busy} onclick={() => reply(invite, 'decline')}>Decline</Button>
        <Button variant="primary" disabled={busy} onclick={() => reply(invite, 'join')}>Join project</Button>
      </div>
    </Card>
  {:else}
    <p class="dim">No pending invitations.</p>
  {/each}
</div>

<style>
  .invitations { display: grid; gap: 12px; grid-template-columns: minmax(0, 1fr); text-align: left; width: 100% }
  p { font-size: 13px }
</style>
