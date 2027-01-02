<script lang="ts">
  import { platforms, type Registration } from './environments'
  import { api, message } from './api'
  import HelpLink from './HelpLink.svelte'
  import { Button, Field, Picker } from './lib/ui'

  // Every machine is a tailnet device: tag:sf-test means the server may work
  // there. Production devices are listed but never selectable.
  let { machine = $bindable(), existing = false, shared = false }: {
    machine: Registration; existing?: boolean; shared?: boolean
  } = $props()
  type Device = Pick<Registration,'name'|'address'|'platform'> & {online: boolean | null; role: 'test' | 'prod'}
  let devices = $state.raw<Device[]>()
  let busy = $state(false)
  let error = $state('')
  async function discover() {
    busy = true
    error = ''
    try { devices = (await api<{devices:Device[]}>('/connections/devices')).devices }
    catch(e) { error = message(e) }
    finally { busy = false }
  }
  function choose(address: string) {
    const device = devices?.find(d => d.address === address)
    if (!device || device.role === 'prod') return
    const previous = devices?.find(d => d.address === machine.address)
    if (!machine.name || machine.name === previous?.name) machine.name = device.name
    machine.address = device.address
    machine.platform = device.platform
  }
</script>

<div class="field">
  <div class="row wrap">
    {#if !existing}
      <Button type="button" disabled={busy} onclick={discover}>{busy ? 'Looking…' : 'Find tagged devices'}</Button>
    {/if}
    <HelpLink page="tailscale" section="1-set-up-access-in-tailscale" label="How to tag a device"/>
  </div>
  {#if error}<small role="alert">{error}</small>
  {:else if devices?.length}
    <Picker label="Tagged devices" value={machine.address} onchange={event => choose(event.currentTarget.value)}>
      <option value="">Select a tagged device</option>
      {#each devices as d}
        <option value={d.address} disabled={d.role === 'prod'}>{d.address} · {platforms[d.platform]} · {d.role === 'prod' ? 'Production' : d.online === null ? 'Unknown' : d.online ? 'Online' : 'Offline'}</option>
      {/each}
    </Picker>
  {:else if devices}<small>No tagged devices are visible to the server.</small>{/if}
</div>
<div class="machine-pair">
  <div class="pair">
    <Field label="Machine name">
      <input required maxlength="120" placeholder="Build machine" bind:value={machine.name}/>
    </Field>
    <Field label="Operating system">
      <Picker bind:value={machine.platform} disabled={existing}>
        {#each Object.entries(platforms).filter(([id]) => id !== 'unknown') as [key, name]}
          <option value={key}>{name}</option>
        {/each}
      </Picker>
    </Field>
  </div>
</div>
<Field label="Tailscale device">
  <input class="mono" required maxlength="200" placeholder="devbox.example.ts.net"
    bind:value={machine.address} spellcheck="false" autocapitalize="off"/>
  <small>Device name, DNS name or tailnet IP. VMs join the tailnet too.</small>
</Field>
<Field label="Dev runner SSH alias (optional)">
  <input class="mono" maxlength="200" placeholder="dev-builder" bind:value={machine.runner} spellcheck="false" autocapitalize="off"/>
  {#if shared && !machine.runner.trim()}
    <small>Leave this blank to use the shared box account for saved checks.</small>
  {:else}
    <small>For a private dev connection, use the SSH alias configured on the server.</small>
  {/if}
</Field>

<style>
  .machine-pair { container: machine-pair / inline-size }
  .pair { grid-template-columns: minmax(0,1.3fr) minmax(0,1fr) }
  /* 158px for the narrower field, plus the 1.3 share and the shared gap. */
  @container machine-pair (width < 375.4px) { .pair { grid-template-columns: minmax(0,1fr) } }
</style>
