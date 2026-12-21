<script lang="ts">
  import { platforms, type Registration } from './environments'
  import { api, message } from './api'
  import HelpLink from './HelpLink.svelte'

  let { machine = $bindable(), existing = false, fixedKind = false }: {
    machine: Registration; existing?: boolean; fixedKind?: boolean
  } = $props()
  type Device = Pick<Registration,'name'|'address'|'platform'> & {online: boolean | null; role: 'dev' | 'test' | 'hv'}
  const roles = { dev: '', test: ' · Test box', hv: ' · Hypervisor' }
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
    if (!device) return
    const previous = devices?.find(d => d.address === machine.address)
    if (!machine.name || machine.name === previous?.name) machine.name = device.name
    machine.address = device.address
    machine.platform = device.platform
  }
</script>

{#if !fixedKind}
  <label class="field">Connection
    <select aria-label="Connection" bind:value={machine.kind}>
      <option value="vm">VM · libvirt</option>
      <option value="tailscale">Tailscale device</option>
    </select>
  </label>
{/if}
{#if machine.kind === 'tailscale'}
  <div class="field">
    <div class="row wrap">
      {#if !existing}
        <button class="btn" type="button" disabled={busy} onclick={discover}>{busy ? 'Looking…' : 'Find tagged devices'}</button>
      {/if}
      <HelpLink page="tailscale" section="1-set-up-access-in-tailscale" label="How to tag a device"/>
    </div>
    {#if error}<small role="alert">{error}</small>
    {:else if devices?.length}
      <select aria-label="Tagged devices" value={machine.address} onchange={event => choose(event.currentTarget.value)}>
        <option value="">Select a tagged device</option>
        {#each devices as d}
          <option value={d.address}>{d.address} · {platforms[d.platform]} · {d.online === null ? 'Unknown' : d.online ? 'Online' : 'Offline'}{roles[d.role]}</option>
        {/each}
      </select>
    {:else if devices}<small>No tagged devices are visible to the server.</small>{/if}
  </div>
{/if}
<div class="pair">
  <label class="field">Machine name
    <input required maxlength="120" placeholder="Build machine" bind:value={machine.name}/>
  </label>
  <label class="field">Operating system
    <select bind:value={machine.platform} disabled={existing}>
      {#each Object.entries(platforms).filter(([id]) => id !== 'unknown') as [key, name]}
        <option value={key}>{name}</option>
      {/each}
    </select>
  </label>
</div>
<label class="field">{machine.kind === 'vm' ? 'Libvirt domain' : 'Tailscale device'}
  <input class="mono" required maxlength="200" placeholder={machine.kind === 'vm' ? 'win-dev' : 'devbox.example.ts.net'}
    bind:value={machine.address} spellcheck="false" autocapitalize="off"/>
  <small>{machine.kind === 'vm'
    ? 'VM name on the server.'
    : 'Device name, DNS name or tailnet IP.'}</small>
</label>
<div class="field">
  <label class="field">Dev runner SSH alias (optional)
    <input class="mono" maxlength="200" placeholder="dev-builder" bind:value={machine.runner} spellcheck="false" autocapitalize="off"/>
  </label>
  <small>Dev machines only. Use an alias from <code>dev_ssh_config</code>.</small>
</div>

<style>
  .pair { display: grid; grid-template-columns: minmax(0,1.3fr) minmax(0,1fr); gap: 12px }
  @media (max-width: 420px) { .pair { grid-template-columns: minmax(0,1fr) } }
</style>
