<script lang="ts">
  import Server from '@lucide/svelte/icons/server'
  import { trust, type Trusted } from './trust.svelte'
  import { Button, Card, Status } from './lib/ui'

  // A machine DevOps wants the server to connect to. The owner's tap is the
  // approval: the server compares the host key again and sets the rest up.
  let { device }: { device: Trusted } = $props()
</script>

<Card as="section" pad class="trust" aria-label={'Connection to ' + device.name}>
  <h3 class="row"><Status state="you" label="Your call" size="dense" decorative/><Server size={15}/>Let the server connect to {device.name}?</h3>
  <p class="small dim">DevOps can then set it up and check it. Work of your projects runs there as <strong>{device.account}</strong>.</p>
  <dl class="small">
    <dt>Address</dt><dd>{device.address}</dd>
    <dt>Host key</dt><dd class="mono">{device.fingerprint}</dd>
  </dl>
  {#if trust.error}<p class="small bad" role="alert">{trust.error}</p>{/if}
  <div class="row wrap actions">
    <Button disabled={!!trust.busy} onclick={() => trust.decide(device, 'decline')}>Not now</Button>
    <Button variant="primary" disabled={!!trust.busy} onclick={() => trust.decide(device, 'approve')}>
      {trust.busy === device.id ? 'Checking…' : 'Approve'}
    </Button>
  </div>
</Card>

<style>
  :global(.trust) { border-color: var(--blue-edge); gap: 8px }
  h3 { font-size: 14px; gap: 7px; overflow-wrap: anywhere }
  p { margin: 0 }
  dl { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 3px 12px; margin: 0 }
  dt { color: var(--dim) }
  dd { margin: 0; overflow-wrap: anywhere }
  .actions { justify-content: flex-end }
</style>
