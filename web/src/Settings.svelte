<script lang="ts">
  import { Button, Card, Field, NavItem, Status, Tabs } from './lib/ui'
  import ArrowLeft from '@lucide/svelte/icons/arrow-left'
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import BookOpen from '@lucide/svelte/icons/book-open'
  import WorkspacePage from './WorkspacePage.svelte'
  import Deferred from './Deferred.svelte'
  import PresetEditor from './PresetEditor.svelte'
  import Skills from './Skills.svelte'
  import Members from './Members.svelte'
  import Connections from './Connections.svelte'
  import Vault from './Vault.svelte'
  import Research from './Research.svelte'
  import ExposureExceptions from './ExposureExceptions.svelte'
  import ChatHistorySettings from './ChatHistorySettings.svelte'
  import ServerUpdate from './ServerUpdate.svelte'
  import ServerLimits from './ServerLimits.svelte'
  import DecisionSettings from './DecisionSettings.svelte'
  import ServerTurns from './ServerTurns.svelte'
  import CommandsDefault from './CommandsDefault.svelte'
  import ServerDefaults from './ServerDefaults.svelte'
  import ProjectForm from './ProjectForm.svelte'
  import HelpLink from './HelpLink.svelte'
  import { api, message } from './api'
  import { profiles, styles } from './converter/options'
  import { workspace as ws, type GlobalPage } from './workspace.svelte'
  import Badge from './Badge.svelte'
  import { levelLabels, type Level } from './attention'
  import { attention } from './attention.svelte'

  let { global = false }: { global?: boolean } = $props()
  let globalSection = $derived(ws.route.global ?? '1')
  let managed = $derived(ws.data!.projects.filter(p => p.role === 'admin'))
  let manage = $derived(ws.data!.is_owner || managed.length > 0)
  function show(next: GlobalPage) {
    ws.navigate({ global: next, preset: undefined })
  }
  /** A vault kind whose add form opens when Vault mounts, from Research → Add key. */
  let vaultAdd = $state<string>()
  let section = $derived(global ? (globalSection === '1' ? undefined : globalSection) : ws.route.settings)
  // Members keep their own keys there once they are in a project.
  let vault = $derived(!!ws.data && (ws.data.is_owner || ws.data.projects.length > 0))
  let areas = $derived({ ...attention.levels.areas,
    tokens: (ws.project && attention.levels.projectTokens[ws.project.id]) || 'none',
    github: (ws.project && attention.levels.projectGithub[ws.project.id]) || 'none' } as Record<string, Level>)
  let theme = $state(ws.data!.preferences.theme)
  let profile = $state(ws.data!.preferences.profile)
  let style = $state(ws.data!.preferences.style)
  let converter_profile = $state(ws.data!.preferences.converter_profile)
  let converter_style = $state(ws.data!.preferences.converter_style)
  const previewProfiles = ['Default', 'Compact', 'Reading']
  const previewStyles = ['Dark', 'Light', 'Sepia']
  let valid = $derived(previewProfiles.includes(profile) && previewStyles.includes(style))
  let saved = $state(false)
  let busy = $state(false)
  let error = $state('')
  let choices = $derived({ theme, profile, style, converter_profile, converter_style })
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
    <span id={'settings-' + area + '-status'} hidden>{area === 'server' ? 'Update available' : levelLabels[areas[area]]}</span>
  {/if}
{/snippet}
{#snippet sections()}
  <div class="page-tools">
    <Tabs label="Settings sections">
      <NavItem pressed={!ws.route.settings} onclick={() => ws.navigate({ settings: undefined, preset: undefined })}>General</NavItem>
      <NavItem pressed={ws.route.settings === 'presets'} onclick={() => ws.navigate({ settings: 'presets' })}>Model presets</NavItem>
      <NavItem pressed={ws.route.settings === 'skills'} onclick={() => ws.navigate({ settings: 'skills', preset: undefined })}>Skills</NavItem>
      {#if ws.project!.role === 'admin'}
        <NavItem pressed={ws.route.settings === 'members'} onclick={() => ws.navigate({ settings: 'members', preset: undefined })}>Members</NavItem>
        <NavItem pressed={ws.route.settings === 'github'} onclick={() => ws.navigate({ settings: 'github', preset: undefined })}
          aria-describedby={areas.github === 'none' ? undefined : 'settings-github-status'}>GitHub{@render flag('github')}</NavItem>
      {/if}
      <NavItem pressed={ws.route.settings === 'connections'} onclick={() => ws.navigate({ settings: 'connections', preset: undefined })}
        aria-describedby={areas.connections === 'none' ? undefined : 'settings-connections-status'}>Connections{@render flag('connections')}</NavItem>
      <NavItem pressed={ws.route.settings === 'tokens'} onclick={() => ws.navigate({ settings: 'tokens', preset: undefined })}
        aria-describedby={areas.tokens === 'none' ? undefined : 'settings-tokens-status'}>Tokens{@render flag('tokens')}</NavItem>
      <NavItem pressed={ws.route.settings === 'releases'} onclick={() => ws.navigate({ settings: 'releases', preset: undefined })}>Releases</NavItem>
    </Tabs>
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
        <Button onclick={() => ws.navigate({ global: undefined })}>
          <ArrowLeft size={14}/>{ws.project ? 'Back to project' : 'Back'}
        </Button>
      {:else}
        <HelpLink page="workspace" label="Subfloor help"/>
      {/if}
    {/snippet}
    {#snippet tabs()}
      {#if global}
        <div class="page-tools">
          <Tabs label="Global settings sections">
            <NavItem pressed={globalSection === '1'} onclick={() => show('1')}>General</NavItem>
            <NavItem pressed={globalSection === 'defaults'} onclick={() => show('defaults')}>Defaults</NavItem>
            <NavItem pressed={globalSection === 'connections'} onclick={() => show('connections')}
              aria-describedby={areas.connections === 'none' ? undefined : 'settings-connections-status'}>Connections{@render flag('connections')}</NavItem>
            {#if vault}
              <NavItem pressed={globalSection === 'vault'} onclick={() => { vaultAdd = undefined; show('vault') }}
                aria-describedby={areas.vault === 'none' ? undefined : 'settings-vault-status'}>Vault{@render flag('vault')}</NavItem>
            {/if}
            <NavItem pressed={globalSection === 'research'} onclick={() => show('research')}
              aria-describedby={areas.research === 'none' ? undefined : 'settings-research-status'}>Research{@render flag('research')}</NavItem>
            {#if manage}
              <NavItem pressed={globalSection === 'dependabot'} onclick={() => show('dependabot')}>Dependabot</NavItem>
              <NavItem pressed={globalSection === 'machines'} onclick={() => show('machines')}>VM pool</NavItem>
            {/if}
            {#if ws.data!.is_owner}
              <NavItem pressed={globalSection === 'analytics'} onclick={() => show('analytics')}>Token analytics</NavItem>
              <NavItem pressed={globalSection === 'server'} onclick={() => show('server')}
                aria-describedby={areas.server === 'none' ? undefined : 'settings-server-status'}>Server{@render flag('server')}</NavItem>
            {/if}
          </Tabs>
        </div>
      {:else}
        {@render sections()}
      {/if}
    {/snippet}
    {#if section === 'presets'}
      <PresetEditor/>
    {:else if section === 'defaults'}
      <div class="defaults">
        <PresetEditor global/>
        {#if ws.data!.is_owner}
          <ServerDefaults/>
          <CommandsDefault/>
        {/if}
      </div>
    {:else if global && (section === 'dependabot' || section === 'machines')}
      {#if !manage}
        <p class="page-note" role="status">Only project admins and the server owner can manage these settings.</p>
      {:else if section === 'dependabot'}
        <Deferred inline label="Dependabot settings" load={() => import('./DependabotSettings.svelte')}>
          {#snippet children(Dependabot)}<Dependabot/>{/snippet}
        </Deferred>
      {:else}
        <Deferred inline label="VM pool" load={() => import('./MachinePool.svelte')}>
          {#snippet children(Pool)}<Pool/>{/snippet}
        </Deferred>
      {/if}
    {:else if section === 'github' && ws.project?.role === 'admin'}
      {#await import('./GitHubSettings.svelte')}
        <p class="dim" role="status">Opening GitHub settings…</p>
      {:then github}
        <github.default/>
      {:catch}
        <p class="alert" role="alert">Couldn’t open GitHub settings. Reload this page to try again.</p>
      {/await}
    {:else if section === 'connections'}
      <Connections openVault={global && vault ? () => show('vault') : undefined}/>
    {:else if section === 'vault' && vault}
      <Vault add={vaultAdd} rotate={ws.route.rotate}/>
    {:else if section === 'research' && global}
      <Research addKey={vault ? kind => { vaultAdd = kind; show('vault') } : undefined}/>
    {:else if section === 'analytics' && global && ws.data?.is_owner}
      {#await import('./TokenAnalytics.svelte')}
        <p class="dim" role="status">Opening token analytics…</p>
      {:then analytics}
        <analytics.default/>
      {:catch}
        <p class="alert" role="alert">Couldn’t open token analytics. Reload this page to try again.</p>
      {/await}
    {:else if section === 'server' && global && ws.data?.is_owner}
      <ServerUpdate/>
      <ServerTurns/>
      <ServerLimits/>
      <DecisionSettings addKey={() => { vaultAdd = 'typesafe'; show('vault') }}/>
      <ExposureExceptions server/>
    {:else if section === 'releases' && ws.project}
      {#await import('./ReleaseSettings.svelte')}
        <p class="dim" role="status">Opening releases…</p>
      {:then releases}
        {#key ws.project.id}<releases.default/>{/key}
      {:catch}
        <p class="alert" role="alert">Couldn’t open releases. Reload this page to try again.</p>
      {/await}
    {:else if section === 'tokens' && ws.project}
      {#key ws.project.id}<Vault project={ws.project.id} rotate={ws.route.rotate}/>{/key}
    {:else}
      {#if global}
        <div class="scope row wrap">
          <div class="grow">
            <h2>Personal preferences</h2>
            <p>Appearance and chat history follow your account across projects.</p>
          </div>
          {#if manage}
            <div class="shared">
              <strong>Project administration · {managed.length} {managed.length === 1 ? 'project' : 'projects'}</strong>
              <p>Dependabot defaults apply to projects you administer. {ws.data!.is_owner ? 'You also manage the shared VM pool as server owner.' : 'The server owner manages the shared VM pool.'}</p>
            </div>
          {/if}
        </div>
      {:else if ws.project?.role === 'admin'}
        <div class="scope row wrap">
          <p class="grow">This project keeps its own repository, dev target and verification commands.</p>
          <button class="link" onclick={() => show('dependabot')}>Dependabot defaults</button>
          <button class="link" onclick={() => show('machines')}>VM pool</button>
        </div>
      {/if}
      <div class={['panels', { personal: global }]}>
        {#if !global}
          <Card as="section" class="panel">
            <h2 class="row"><FolderGit2 size={18} class="accent"/> Project</h2>
            <ProjectForm project={ws.project}/>
          </Card>
        {/if}
        <div class="preferences">
          <Card as="section" class="panel">
            <h2 class="row"><BookOpen size={18} class="accent"/> Appearance</h2>
            {#if !global}<p class="page-note">Personal preferences for all your projects.</p>{/if}
            <form class="fields" onsubmit={save}>
              <Field label="App theme">
                <select bind:value={theme}>
                  <option>Dark</option><option>Light</option><option>System</option>
                </select>
              </Field>
              <div>
                <h3>MD Converter</h3>
                <p class="dim small">Your defaults across projects.</p>
              </div>
              <div class="pair">
                <Field label="Preset profile">
                  <select bind:value={converter_profile}>
                    {#each profiles as item}<option value={item.id}>{item.label}</option>{/each}
                  </select>
                </Field>
                <Field label="Converter style">
                  <select bind:value={converter_style}>
                    {#each styles as item}<option value={item.id}>{item.label}</option>{/each}
                  </select>
                </Field>
              </div>
              <div>
                <h3>Quick preview</h3>
                <p class="dim small">The plain view behind MD Converter.</p>
              </div>
              <div class="pair">
                <Field label="Profile">
                  <select bind:value={profile}>
                    {#if !previewProfiles.includes(profile)}<option disabled>{profile}</option>{/if}
                    {#each previewProfiles as item}<option>{item}</option>{/each}
                  </select>
                </Field>
                <Field label="Style">
                  <select bind:value={style}>
                    {#if !previewStyles.includes(style)}<option disabled>{style}</option>{/if}
                    {#each previewStyles as item}<option>{item}</option>{/each}
                  </select>
                </Field>
              </div>
              {#if !valid}
                <p class="alert" role="alert">Your previous preview settings are unavailable. Choose a supported profile and style.</p>
              {/if}
              {#if error}<p class="alert" role="alert">{error}</p>{/if}
              <div class="actions">
                {#if saved && !changes.length}<span class="small row" role="status"><Status state="done" label="Saved" written/></span>{/if}
                <Button type="submit" disabled={busy || !changes.length}>Save preferences</Button>
              </div>
            </form>
          </Card>
          {#if !global && ws.project}
            {#key ws.project.id}<ExposureExceptions project={ws.project.id}/>{/key}
          {/if}
          <ChatHistorySettings/>
        </div>
      </div>
    {/if}
  </WorkspacePage>
{/if}

<style>
  .scope { gap: 12px 24px; margin-bottom: var(--section-gap); font-size: 13px; overflow-wrap: anywhere }
  .scope .grow { flex-basis: 330px }
  .scope h2 { margin-bottom: 5px }
  .scope p { color: var(--dim) }
  .scope strong + p { margin-top: 5px }
  .scope .shared { flex: 1 1 340px }
  .scope .link { min-height: 36px }
  .defaults { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--section-gap) }
  .defaults :global(.panel) { padding: var(--panel-padding) }
  .panels { display: grid; grid-template-columns: minmax(0,1.35fr) minmax(0,1fr); align-items: start; gap: var(--section-gap) }
  .preferences { display: grid; gap: var(--section-gap); min-width: 0 }
  .personal { grid-template-columns: repeat(2, minmax(0, 1fr)) }
  .personal .preferences { display: contents }
  .panels :global(.panel) { padding: var(--panel-padding) }
  h2 { margin-bottom: 20px }
  h3 + p { margin-top: 5px }
  .pair { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px }
  @media (max-width: 750px) { .panels { grid-template-columns: minmax(0,1fr) } }
</style>
