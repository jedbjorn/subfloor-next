<script lang="ts">
  // Global settings → Token analytics: the v1 Manager's page, over every project.
  import { onMount } from 'svelte'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import { Button, Card, Field, Picker, Segmented, Tag } from './lib/ui'
  import { api, message } from './api'
  import { providers } from './models.svelte'
  import AnalyticsChart from './AnalyticsChart.svelte'
  import { buckets, classes, modes, ranges, tokens, total, totals,
    type Analytics, type Measure, type Mode, type Panel, type Session } from './analytics'

  let project = $state('')
  let harness = $state('')
  let model = $state('')
  let range = $state<number>(7)
  let mode = $state<Mode>('raw')
  let picked = $state<Measure>(null)
  let data = $state.raw<Analytics>()
  /** The days the shown data covers: the range, and 7 more per "More". */
  let days = $state(7)
  let loading = $state(false)
  let error = $state('')
  let asked = 0

  async function load(next = days) {
    const mine = ++asked
    loading = true
    error = ''
    const query = new URLSearchParams({ days: String(next), tz: Intl.DateTimeFormat().resolvedOptions().timeZone })
    if (project) query.set('project', project)
    if (harness) query.set('harness', harness)
    if (model) query.set('model', model)
    try {
      const read = await api<Analytics>('/server/analytics?' + query)
      if (mine !== asked) return
      data = read
      days = next
    } catch (e) {
      if (mine === asked) error = message(e)
    } finally {
      if (mine === asked) loading = false
    }
  }
  onMount(() => { void load(7) })

  const harnessName = (id: string | null) => id ? providers[id as keyof typeof providers] ?? id : 'Unknown harness'
  let sessions = $derived(data?.sessions ?? [])
  let figures = $derived(totals(sessions, days, mode))
  // A class that nothing reports any more cannot stay picked.
  let measure = $derived(picked && picked !== 'agents' && figures.value[picked] == null ? null : picked)
  let chart = $derived(buckets(sessions, days, mode, measure).buckets)
  let agentDays = $derived(buckets(sessions, days, mode, 'agents').buckets)
  let agentAverage = $derived(agentDays.reduce((sum, b) => sum + b.value!, 0) / agentDays.length)
  let agentHint = $derived.by(() => {
    const active = agentDays.filter(b => b.value)
    return `average distinct agents (project + shell) per day over all ${agentDays.length} days`
      + (active.length ? ` · ${(active.reduce((sum, b) => sum + b.value!, 0) / active.length).toFixed(1)}`
        + ` on the ${active.length} active day(s) · peak ${Math.max(...agentDays.map(b => b.value!))}` : '')
  })
  let hint = $derived(mode === 'avg' ? `per shell — window total over ${figures.shells} shell(s) (project + shell)`
    : mode === 'hours' ? `per shell hour — window total over ${figures.hours.toFixed(1)} h of turns; `
      + `${figures.unmatched} of ${sessions.length} session(s) have no matching turn time and are left out`
    : undefined)
  let peak = $derived(buckets(sessions, days, mode, null).buckets.reduce((a, b) => (b.value ?? 0) > (a.value ?? 0) ? b : a))
  let title = $derived((measure === 'agents' ? 'Agents active per day —'
    : (classes.find(([key]) => key === measure)?.[1] ?? 'Total')
      + (mode === 'avg' ? ' tokens per shell —' : mode === 'hours' ? ' tokens per shell hour —' : ' tokens —'))
    + ` last ${days} days — `
    + [data?.projects.find(p => p.id === project)?.name ?? 'all projects',
       harness ? harnessName(harness) : 'all harnesses', model].filter(Boolean).join(' · '))

  const localDay = (ms: number) => new Date(ms).toLocaleDateString(undefined,
    { weekday: 'short', year: 'numeric', month: 'short', day: 'numeric' })
  const localTime = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
  let byDay = $derived.by(() => {
    const list = new Map<string, Session[]>()
    for (const s of sessions) {
      const day = localDay(s.started)
      const found = list.get(day)
      if (found) found.push(s)
      else list.set(day, [s])
    }
    return [...list]
  })
  /** The sessions opened: their details are only drawn then. */
  let open = $state<Record<string, boolean>>({})
  let openDays = $state<Record<string, boolean>>({})
  const id = (s: Session) => [s.chat, s.shell, s.harness, s.started].join()

  function narrow(changed: 'project' | 'harness' | 'model') {
    if (changed === 'project') harness = model = ''
    void load(range)
  }
  const stats = (s: Session) => [
    ['input', tokens(s.input)], ['output', tokens(s.output)], ['cache read', tokens(s.cache_read)],
    ['cache write', tokens(s.cache_write)], ...(s.reasoning == null ? [] : [['reasoning', tokens(s.reasoning)]]),
  ]
</script>

{#snippet card(key: Measure, label: string, value: string, tip: string | undefined)}
  <button type="button" class="stat-card" aria-pressed={measure === key} title={tip}
    onclick={() => picked = measure === key ? null : key}>
    <span class="label">{label}</span>
    <span class="value">{value}</span>
  </button>
{/snippet}

{#snippet panel(label: string, shipped: Panel | undefined)}
  <Card class="panel-card">
    <span class="micro">{label}</span>
    <div class="big">{shipped?.total ?? 0}</div>
    {#each shipped?.items ?? [] as item}
      {const number = $derived(item.number ? '#' + item.number : '')}
      {const text = $derived((project ? '' : item.project + ' · ') + (item.title ?? ''))}
      <div class="usage-row" title={number + ' ' + text}>
        <span class="number">{number}</span><span class="truncate">{text}</span>
      </div>
    {/each}
  </Card>
{/snippet}

<section class="analytics" aria-label="Token analytics" aria-busy={loading}>
  <header class="head">
    <div>
      <p class="micro">Cross-project usage</p>
      <h2 class="t-h1">Token Analytics</h2>
      <p class="dim">Token usage and activity across all projects.</p>
    </div>
    <div class="tools">
      {#if data}<span class="small dim">{data.project_count} {data.project_count === 1 ? 'project' : 'projects'}</span>{/if}
      <Button size="sm" disabled={loading} onclick={() => load(range)}><RefreshCw size={13} class={loading ? 'spin' : ''}/>Refresh</Button>
    </div>
  </header>

  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if !data}
    {#if loading}<p class="dim" role="status">loading…</p>{/if}
  {:else}
    <div class="view" inert={loading}>
      {#snippet projectLabel()}<span class="micro">Project</span>{/snippet}
      {#snippet harnessLabel()}<span class="micro">Harness</span>{/snippet}
      {#snippet modelLabel()}<span class="micro">Model</span>{/snippet}
      <div class="filter-row page-tools">
        <Field label={projectLabel} dense class="filter">
          <Picker aria-label="Project" bind:value={project} onchange={() => narrow('project')}>
            <option value="">All</option>
            {#each data.projects as p}<option value={p.id}>{p.name}</option>{/each}
          </Picker>
        </Field>
        <Field label={harnessLabel} dense class="filter">
          <Picker aria-label="Harness" bind:value={harness} onchange={() => narrow('harness')}>
            <option value="">All</option>
            {#each data.harnesses as h}<option value={h}>{harnessName(h)}</option>{/each}
          </Picker>
        </Field>
        <Field label={modelLabel} dense class="filter">
          <Picker aria-label="Model" bind:value={model} onchange={() => narrow('model')}>
            <option value="">All</option>
            {#each data.models as m}<option value={m}>{m}</option>{/each}
          </Picker>
        </Field>
        <div class="switches">
          <Segmented label="Period" options={ranges.map(([label, value]) => ({ label, value: String(value) }))}
            value={days <= range ? String(range) : ''} onchange={value => { range = Number(value); void load(range) }}/>
          <Segmented label="Figures" options={modes.map(([value, label]) => ({ value, label }))} bind:value={mode}/>
        </div>
      </div>

      <div class="cards">
        {#each classes as [key, label]}
          {#if key !== 'reasoning' || figures.value[key] != null}
            {@render card(key, label, tokens(mode === 'hours' ? figures.value[key] : figures.value[key] ?? 0), hint)}
          {/if}
        {/each}
        {@render card('agents', 'Agents / day', agentAverage.toFixed(1), agentHint)}
      </div>

      <Card class="graph"><AnalyticsChart {title} days={chart} {mode} {measure}/></Card>

      <div class="panels">
        <Card class="panel-card">
          <span class="micro">Favorite model by role</span>
          {#if !data.favorites.length}<div class="big">—</div>{/if}
          {#each data.favorites as favorite}
            <div class="usage-row">
              <Tag>{favorite.role === 'OPS' ? 'DevOps' : favorite.role}</Tag><span class="truncate">{favorite.model}</span>
              <span class="dim">— {favorite.sessions} session(s)</span>
            </div>
          {/each}
        </Card>
        <Card class="panel-card">
          <span class="micro">{mode === 'avg' ? 'Peak day / shell' : mode === 'hours' ? 'Peak day / shell hr' : 'Peak day'}</span>
          <div class="big">{peak.value ? tokens(peak.value) : '—'}</div>
          {#if peak.value}
            <div class="usage-row">{peak.date.toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' })} — all models</div>
          {/if}
        </Card>
      </div>
      <div class="panels">
        {@render panel('Features shipped', data.panels.features)}
        {@render panel('Specs shipped', data.panels.specs)}
        {@render panel('Docs outstanding', data.panels.docs)}
      </div>

      <div class="days">
        {#if !sessions.length}<p class="dim">No sessions in the loaded window.</p>{/if}
        {#each byDay as [day, list] (day)}
          <Card class="day">
            <details class="session-day" open={openDays[day]} ontoggle={e => openDays[day] = e.currentTarget.open}>
              <summary>{day}</summary>
              {#if openDays[day]}
                {#each list as s (id(s))}
                  <details class="session" open={open[id(s)]} ontoggle={e => open[id(s)] = e.currentTarget.open}>
                    <summary>
                      <span class="time">{localTime(s.started)}–{localTime(s.ended)}</span>
                      {#if !project}<Tag>{s.project_name}</Tag>{/if}
                      <Tag tone={s.shell ? undefined : 'warn'}>{s.shell ?? 'unattributed'}</Tag>
                      <Tag>{harnessName(s.harness)}</Tag>
                      {#if s.models}<span class="model dim">{s.models}</span>{/if}
                      <span class="name truncate">{s.title && s.title.length > 100 ? s.title.slice(0, 100) + '…' : s.title ?? ''}</span>
                      <span class="count">{tokens(total(s) || null)}</span>
                    </summary>
                    {#if open[id(s)]}
                      <div class="detail">
                        {#if s.title && s.title.length > 100}<div class="small">{s.title}</div>{/if}
                        <div class="stats">
                          {#each stats(s) as [name, value]}<span class="stat">{name} <b>{value}</b></span>{/each}
                        </div>
                        <div class="stats">
                          <span class="stat">project <b>{s.project_name}</b></span>
                          {#if s.status !== 'ok'}<span class="stat">status <b>{s.status}</b></span>{/if}
                        </div>
                        {#if s.session}<code>{s.session}</code>{/if}
                      </div>
                    {/if}
                  </details>
                {/each}
              {/if}
            </details>
          </Card>
        {/each}
        {#if data.older}
          <div class="more"><Button variant="quiet" onclick={() => load(days + 7)}>More ↓ (7 more days)</Button></div>
        {/if}
      </div>
    </div>
  {/if}
</section>

<style>
  .analytics { padding-bottom: 24px }
  .head { display: flex; align-items: flex-end; justify-content: space-between; flex-wrap: wrap; gap: 12px; margin-bottom: 22px }
  .head h2 { margin: 0 }
  .head .dim { margin-top: 8px }
  .tools { display: flex; align-items: center; gap: 10px; margin-left: auto }
  .micro { margin: 0 0 4px; color: var(--dim); font-size: 10px; text-transform: uppercase; letter-spacing: .15em }
  .view { display: grid; grid-template-columns: minmax(0, 1fr); gap: 24px }
  .filter-row { align-items: flex-end; margin-bottom: 0 }
  .filter-row :global(.filter) { flex: 0 1 auto; min-width: 160px }
  .switches { display: flex; flex-direction: column; align-items: flex-end; gap: 6px; margin-left: auto }
  .cards { display: flex; flex-wrap: wrap; gap: 6px }
  .stat-card {
    flex: 1 1 120px; flex-direction: column; align-items: flex-start; gap: 2px; padding: 8px 11px; text-align: left;
    border: 1px solid var(--line); border-radius: var(--control-radius); background: var(--raised); color: var(--dim);
  }
  .stat-card[aria-pressed=true] {
    border-color: var(--blue); color: var(--ink); box-shadow: 0 0 0 1px color-mix(in srgb, var(--blue) 35%, transparent);
  }
  .label { font-size: 11.5px; text-transform: uppercase; letter-spacing: .04em }
  .value { color: var(--ink); font-size: 20px; font-weight: 600 }
  .view :global(.graph) { padding: 14px 16px }
  .panels { display: flex; gap: 6px }
  .panels :global(.panel-card) { flex: 1 1 0; min-width: 0; padding: 14px 16px }
  .filter-row .micro { margin: 0 }
  .big { margin: 2px 0 4px; font-size: 24px; font-weight: 600 }
  .usage-row { display: flex; align-items: center; gap: 6px; min-width: 0; padding: 2px 0; font-size: 12.8px; white-space: nowrap; overflow: hidden }
  .number { flex: none; color: var(--blue-text); font-variant-numeric: tabular-nums }
  .days { display: grid; grid-template-columns: minmax(0, 1fr); gap: 6px }
  .days :global(.day) { padding: 12px 16px 6px }
  .session + .session { border-top: 1px solid var(--line) }
  summary { display: flex; align-items: center; gap: 8px; padding: 6px 0; cursor: pointer; list-style: none; font-size: 13.5px }
  .session-day > summary { display: list-item; list-style: revert; font-weight: 600 }
  .session-day > summary::-webkit-details-marker { display: inline }
  .session > summary::-webkit-details-marker { display: none }
  .time { color: var(--dim); white-space: nowrap; font-variant-numeric: tabular-nums }
  .model { white-space: nowrap; font-size: 12.5px }
  .name { flex: 1 }
  .count { margin-left: auto; color: var(--blue-text); white-space: nowrap; font-variant-numeric: tabular-nums }
  .detail { padding: 3px 0 10px 16px; overflow-wrap: anywhere }
  .stats { display: flex; flex-wrap: wrap; gap: 4px 19px; padding: 0 3px }
  .stat { color: var(--dim); font-size: 10px; text-transform: uppercase; letter-spacing: .15em }
  .stat b { color: var(--soft); font-weight: 500 }
  code { display: block; margin-top: 5px; color: var(--dim); font-size: 11.5px }
  .more { margin: 10px 0; text-align: center }
  @media (max-width: 720px) {
    .panels { flex-direction: column }
    .filter-row { align-items: stretch }
    .filter-row :global(.filter) { flex: 1 1 30%; min-width: 0; max-width: none }
    .switches { flex-basis: 100%; align-items: flex-start; margin: 4px 0 0 }
    .stat-card { flex-basis: 30% }
    summary { flex-wrap: wrap }
    .name { flex-basis: 100%; order: 5 }
  }
  @media (max-width: 420px) {
    .filter-row :global(.filter) { flex-basis: 100% }
    .stat-card { flex-basis: 45% }
    .stats { column-gap: 10px }
  }
</style>
