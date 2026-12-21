<script lang="ts">
  import Check from '@lucide/svelte/icons/check'
  import ArrowLeft from '@lucide/svelte/icons/arrow-left'
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import BookOpen from '@lucide/svelte/icons/book-open'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import WorkspacePage from './WorkspacePage.svelte'
  import PresetEditor from './PresetEditor.svelte'
  import Skills from './Skills.svelte'
  import Members from './Members.svelte'
  import Connections from './Connections.svelte'
  import Vault from './Vault.svelte'
  import Research from './Research.svelte'
  import ChatHistorySettings from './ChatHistorySettings.svelte'
  import ProjectForm from './ProjectForm.svelte'
  import HelpLink from './HelpLink.svelte'
  import { docsUrl } from './documentation'
  import { api, message } from './api'
  import { profiles, styles } from './converter/options'
  import { workspace as ws } from './workspace.svelte'
  import Badge from './Badge.svelte'
  import { levelLabels, type Level } from './attention'
  import { attention } from './attention.svelte'

  let { global = false }: { global?: boolean } = $props()
  let globalSection = $state<'general' | 'connections' | 'vault' | 'research'>('general')
  /** A vault kind whose add form opens when Vault mounts, from Research → Add key. */
  let vaultAdd = $state<string>()
  let section = $derived(global ? (globalSection === 'general' ? undefined : globalSection) : ws.route.settings)
  let areas = $derived({ ...attention.levels.areas,
    tokens: (ws.project && attention.levels.projectSettings[ws.project.id]) || 'none' } as Record<string, Level>)
  let theme = $state(ws.data!.preferences.theme)
  let profile = $state(ws.data!.preferences.profile)
  let style = $state(ws.data!.preferences.style)
  let converter_profile = $state(ws.data!.preferences.converter_profile)
  let converter_style = $state(ws.data!.preferences.converter_style)
  let converter_direct = $state(ws.data!.preferences.converter_direct)
  const previewProfiles = ['Default', 'Compact', 'Reading']
  const previewStyles = ['Dark', 'Light', 'Sepia']
  let valid = $derived(previewProfiles.includes(profile) && previewStyles.includes(style))
  let saved = $state(false)
  let busy = $state(false)
  let error = $state('')
  let choices = $derived({ theme, profile, style, converter_profile, converter_style, converter_direct })
  let changes = $derived(Object.entries(choices).filter(
    ([key, value]) => value !== ws.data!.preferences[key as keyof typeof choices]))
  async function save(e: SubmitEvent) {
    e.preventDefault()
    busy = true
    error = ''
    try {
      await api('/preferences', Object.fromEntries(changes))
      await ws.refresh()
      saved = true
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
</script>

{#snippet flag(area: string)}
  {#if areas[area] !== 'none'}
    <Badge kind="settings" size="inline" level={areas[area]} decorative/>
    <span id={'settings-' + area + '-status'} hidden>{levelLabels[areas[area]]}</span>
  {/if}
{/snippet}
{#snippet sections()}
  <div class="page-tools">
    <div class="segments" role="group" aria-label="Settings sections">
      <button aria-pressed={!ws.route.settings} onclick={() => ws.navigate({ settings: undefined, preset: undefined })}>General</button>
      <button aria-pressed={ws.route.settings === 'presets'} onclick={() => ws.navigate({ settings: 'presets' })}>Model presets</button>
      <button aria-pressed={ws.route.settings === 'skills'} onclick={() => ws.navigate({ settings: 'skills', preset: undefined })}>Skills</button>
      {#if ws.project!.role === 'admin'}
        <button aria-pressed={ws.route.settings === 'members'} onclick={() => ws.navigate({ settings: 'members', preset: undefined })}>Members</button>
        <button aria-pressed={ws.route.settings === 'github'} onclick={() => ws.navigate({ settings: 'github', preset: undefined })}>GitHub</button>
      {/if}
      <button aria-pressed={ws.route.settings === 'connections'} onclick={() => ws.navigate({ settings: 'connections', preset: undefined })}
        aria-describedby={areas.connections === 'none' ? undefined : 'settings-connections-status'}>Connections{@render flag('connections')}</button>
      {#if ws.data!.is_owner}
        <button aria-pressed={ws.route.settings === 'tokens'} onclick={() => ws.navigate({ settings: 'tokens', preset: undefined })}
          aria-describedby={areas.tokens === 'none' ? undefined : 'settings-tokens-status'}>Tokens{@render flag('tokens')}</button>
      {/if}
    </div>
  </div>
{/snippet}

{#if section === 'skills'}
  <Skills {sections}/>
{:else if section === 'members' && ws.project?.role === 'admin'}
  <Members {sections}/>
{:else}
  <WorkspacePage title={global ? 'Global settings' : 'Settings'}>
    {#snippet info()}Signed in as {ws.data!.user} · {global ? location.host : 'Project ' + ws.project!.role}{/snippet}
    {#snippet actions()}
      {#if global}
        <button class="btn" onclick={() => ws.navigate({ global: undefined })}>
          <ArrowLeft size={14}/>{ws.project ? 'Back to project' : 'Back'}
        </button>
      {:else}
        <a class="btn" href={docsUrl('help/workspace.html')} aria-label="Subfloor Help" target="_blank" rel="noopener noreferrer">
          <span><span class="product">Subfloor&nbsp;</span>Help</span> <ExternalLink size={14}/>
        </a>
        <a class="btn" href={docsUrl('guide/index.html')} target="_blank" rel="noopener noreferrer">
          Feature guide <ExternalLink size={14}/>
        </a>
      {/if}
    {/snippet}
    {#if global}
      <div class="page-tools">
        <div class="segments" role="group" aria-label="Global settings sections">
          <button aria-pressed={globalSection === 'general'} onclick={() => globalSection = 'general'}>General</button>
          <button aria-pressed={globalSection === 'connections'} onclick={() => globalSection = 'connections'}
            aria-describedby={areas.connections === 'none' ? undefined : 'settings-connections-status'}>Connections{@render flag('connections')}</button>
          {#if ws.data!.is_owner}
            <button aria-pressed={globalSection === 'vault'} onclick={() => { vaultAdd = undefined; globalSection = 'vault' }}
              aria-describedby={areas.vault === 'none' ? undefined : 'settings-vault-status'}>Vault{@render flag('vault')}</button>
          {/if}
          <button aria-pressed={globalSection === 'research'} onclick={() => globalSection = 'research'}
            aria-describedby={areas.research === 'none' ? undefined : 'settings-research-status'}>Research{@render flag('research')}</button>
        </div>
      </div>
    {:else}
      {@render sections()}
    {/if}
    {#if section === 'presets'}
      <PresetEditor/>
    {:else if section === 'github' && ws.project?.role === 'admin'}
      {#await import('./GitHubSettings.svelte')}
        <p class="dim" role="status">Opening GitHub settings…</p>
      {:then github}
        <github.default/>
      {:catch}
        <p class="alert" role="alert">Couldn’t open GitHub settings. Reload this page to try again.</p>
      {/await}
    {:else if section === 'connections'}
      <Connections openVault={global && ws.data?.is_owner ? () => globalSection = 'vault' : undefined}/>
    {:else if section === 'vault' && ws.data?.is_owner}
      <Vault add={vaultAdd}/>
    {:else if section === 'research' && global}
      <Research addKey={ws.data?.is_owner ? kind => { vaultAdd = kind; globalSection = 'vault' } : undefined}/>
    {:else if section === 'tokens' && ws.data?.is_owner && ws.project}
      {#key ws.project.id}<Vault project={ws.project.id}/>{/key}
    {:else}
      <div class={['panels', { personal: global }]}>
        {#if !global}
          <section class="surface">
            <h2 class="row"><FolderGit2 size={18} class="accent"/> Project</h2>
            <ProjectForm project={ws.project}/>
          </section>
        {/if}
        <div class="preferences">
          <section class="surface">
            <h2 class="row"><BookOpen size={18} class="accent"/> Appearance</h2>
            <form class="fields" onsubmit={save}>
              <label class="field">App theme
                <select bind:value={theme}>
                  <option>Dark</option><option>Light</option><option>System</option>
                </select>
              </label>
              <div>
                <h3>MD Converter</h3>
                <p class="dim small">Your defaults across projects. <HelpLink page="workspace" section="md-converter"/></p>
              </div>
              <div class="pair">
                <label class="field">Preset profile
                  <select bind:value={converter_profile}>
                    {#each profiles as item}<option value={item.id}>{item.label}</option>{/each}
                  </select>
                </label>
                <label class="field">Converter style
                  <select bind:value={converter_style}>
                    {#each styles as item}<option value={item.id}>{item.label}</option>{/each}
                  </select>
                </label>
              </div>
              <label class="row direct">
                <input type="checkbox" bind:checked={converter_direct}/>
                Open Markdown files from chat directly in MD Converter
              </label>
              <h3>Quick preview</h3>
              <div class="pair">
                <label class="field">Profile
                  <select bind:value={profile}>
                    {#if !previewProfiles.includes(profile)}<option disabled>{profile}</option>{/if}
                    {#each previewProfiles as item}<option>{item}</option>{/each}
                  </select>
                </label>
                <label class="field">Style
                  <select bind:value={style}>
                    {#if !previewStyles.includes(style)}<option disabled>{style}</option>{/if}
                    {#each previewStyles as item}<option>{item}</option>{/each}
                  </select>
                </label>
              </div>
              {#if !valid}
                <p class="alert" role="alert">Your previous preview settings are unavailable. Choose a supported profile and style.</p>
              {/if}
              {#if error}<p class="alert" role="alert">{error}</p>{/if}
              <div class="actions">
                {#if saved && !changes.length}<span class="good small row" role="status"><Check size={15}/> Saved</span>{/if}
                <button type="submit" class="btn" disabled={busy || !changes.length}>Save preferences</button>
              </div>
            </form>
          </section>
          <ChatHistorySettings/>
        </div>
      </div>
    {/if}
  </WorkspacePage>
{/if}

<style>
  .panels { display: grid; grid-template-columns: minmax(0,1.35fr) minmax(0,1fr); align-items: start; gap: var(--section-gap) }
  .preferences { display: grid; gap: var(--section-gap); min-width: 0 }
  .personal { grid-template-columns: repeat(2, minmax(0, 1fr)) }
  .personal .preferences { display: contents }
  section { padding: var(--panel-padding) }
  h2 { margin-bottom: 20px }
  h3 + p { margin-top: 5px }
  .pair { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px }
  .direct { line-height: 1.4; font-weight: 400; cursor: pointer }
  .direct input { width: 16px; height: 16px; accent-color: var(--accent); flex: none; margin: 0 }
  @media (max-width: 600px) {
    .product { display: none }
    a.btn { padding-inline: 8px }
    .segments { width: 100%; flex-wrap: wrap }
    .segments button { padding: 7px 5px; font-size: 11.5px; flex: 1 1 30% }
  }
  @media (max-width: 750px) { .panels { grid-template-columns: minmax(0,1fr) } }
</style>
