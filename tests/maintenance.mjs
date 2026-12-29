// Driven by integration.py --maintenance-ui. All GitHub reads go to a fixture.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { createRequire } from 'node:module'
import { collaborator } from './sharing.mjs'
import { pickModel, modelValue } from './model_field.mjs'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, repo, owner, repository, scenario, extra } = JSON.parse(payload)
const fixture = JSON.parse(readFileSync(scenario, 'utf8'))
const { alerts, pulls } = fixture[repository]
const log = join(dirname(scenario), 'dependabot.log')
// Count GitHub API reads only. The drawer's GET /api/attention also runs `gh auth status`
// (a local sign-in check, logged as "github.com") on its own schedule, which is not a read.
const reads = () => existsSync(log) ? readFileSync(log, 'utf8').split('\n').filter(l => l.startsWith('/repos/')).length : 0
function upstream(alerts, pulls) {
  writeFileSync(scenario, JSON.stringify({ ...fixture, [repository]: { alerts, pulls } }))
}
const origin = 'http://127.0.0.1:' + port
const route = '/?project=' + project + '&tab=admin&admin=Maintenance'
const endpoint = origin + '/api/projects/' + project
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const desktop = { width: 1380, height: 900 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop })
page.setDefaultTimeout(7500)
const issues = []
const posts = []
page.on('pageerror', e => issues.push(e.message))
await page.route('**/*', route => {
  const request = route.request()
  if (new URL(request.url()).origin !== origin || /\/(connections|models\/refresh)$/.test(request.url())) {
    issues.push(request.url())
    return route.abort()
  }
  if (request.method() === 'POST' && request.url().endsWith('/maintenance')) posts.push(request.postDataJSON())
  return route.continue()
})
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const dialog = page.getByRole('dialog')
const calc = page.getByRole('article', { name: 'Calculator' })
const invoices = page.getByRole('article', { name: 'Invoices' })
const alert = calc.getByRole('listitem').filter({ hasText: 'Alert #17' })
const confirm = button('Queue reviewed Build', dialog)
const picker = dialog.getByLabel('Maintenance mode')
const pickup = button('Pick up one', calc)
const saved = name => page.waitForResponse(r => r.url().endsWith('/maintenance') &&
  r.request().method() === 'POST' && (r.request().postDataJSON().operation ?? 'lead') === name)
async function post(path, data) {
  const response = await page.request.post(path, { data })
  assert(response.ok(), await response.text())
  return response.json()
}
async function shot(name) {
  await page.evaluate(() => document.fonts.ready)
  const overflow = await page.locator('body, main, .page-body, .page-toolbar, .segments, article, li, dialog, dialog .body, .fields')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  assert.doesNotMatch(await page.locator('body').innerText(), /PRIVATE_/)
  if (name && process.env.SF_SCREENSHOTS) {
    await page.mouse.move(0, 0)
    await page.screenshot({path: process.env.SF_SCREENSHOTS + '/maintenance-' + name + '.png', animations: 'disabled'})
  }
}
async function act(button, operation, status = 200) {
  const [response] = await Promise.all([saved(operation), button.click()])
  assert.equal(response.status(), status, await response.text())
  await dialog.waitFor({state:'hidden'})
  return response.json()
}
async function mode(project, value) {
  await project.getByRole('button', {name:/Change mode/}).click()
  await picker.selectOption(value)
  await act(button('Save mode', dialog), 'set')
}
async function sync(project = calc) {
  const n = reads()
  await act(button('Sync GitHub', project), 'sync')
  assert.equal(reads(), n + 2)
}
async function defaults() {
  const entry = origin + '/?project=' + project + '&global='
  const save = async name => {
    const [response] = await Promise.all([
      page.waitForResponse(r => r.url().endsWith('/maintenance/defaults') && r.request().method() === 'POST'),
      button(name, dialog).press('Enter'),
    ])
    assert(response.ok(), await response.text())
    await dialog.waitFor({state:'hidden'})
  }
  const header = page.getByRole('region', {name:'Dependabot default'})
  const edit = dialog.getByRole('combobox')
  const expect = async (item, mode, source) => {
    await item.getByText(mode, {exact:true}).waitFor()
    await item.getByText(source, {exact:true}).waitFor()
  }
  const writes = []
  const monitor = r => { if (r.method() === 'POST') writes.push(new URL(r.url()).pathname) }
  page.on('request', monitor)
  await page.goto(entry + '1')
  await button('Dependabot').press('Enter')
  await expect(calc, 'Off', 'Suggested')
  await expect(invoices, 'Off', 'Suggested')
  await controls(page)
  await button('Set default').press('Enter')
  await edit.selectOption('prepare')
  assert(await button('Save default', dialog).isDisabled())
  assert.equal(await dialog.getByText(/Set your maintenance lead/).count(), 2)
  await edit.selectOption('track')
  await dialog.getByText('Applies to 2 of 2 projects').waitFor()
  for (const name of ['Calculator', 'Invoices']) await dialog.getByText(name, {exact:true}).waitFor()
  await dialog.getByText(repository + ' · ', {exact:false}).waitFor()
  await shot('defaults-preview')
  await save('Save default')
  await expect(calc, 'Track only', 'Global')
  await page.reload()
  await expect(invoices, 'Track only', 'Global')
  await button('Override', calc).click()
  await edit.selectOption('off')
  await save('Save project mode')
  await expect(calc, 'Off', 'Project')
  await expect(invoices, 'Track only', 'Global')
  await shot('defaults')
  await page.setViewportSize(phone)
  await shot('defaults-phone')
  await page.setViewportSize({width:320,height:680})
  await button('Use suggested', header).click()
  await dialog.getByText('Applies to 1 of 2 projects').waitFor()
  await dialog.getByText('Unchanged · Calculator').waitFor()
  await shot('defaults-small')
  await page.keyboard.press('Escape')
  await button('GitHub settings', calc).click()
  await page.getByRole('region', {name:'GitHub repository'}).waitFor()
  await controls(page)
  await expect(calc, 'Off', 'Project')
  await button('Use global default', calc).click()
  await save('Save project mode')
  await expect(calc, 'Track only', 'Global')
  await page.setViewportSize(desktop)
  await page.goto(entry + 'dependabot')
  await button('Use suggested', header).press('Enter')
  await save('Save default')
  await expect(calc, 'Off', 'Suggested')
  await expect(invoices, 'Off', 'Suggested')
  await page.getByRole('searchbox', {name:'Find project or repository'}).fill('invoices')
  assert(!await calc.count() && await invoices.count())
  page.off('request', monitor)
  assert.deepEqual(writes, Array(4).fill('/api/maintenance/defaults'))

  // A concurrent save invalidates the displayed preview, even when both
  // projects remain Off. Closing a stale dialog must never resubmit it.
  await button('Set default').click()
  await edit.selectOption('track')
  const path = origin + '/api/maintenance/defaults'
  const { revision } = await (await page.request.get(path)).json()
  const changed = await post(path, { scope:'global', revision, mode:'off' })
  await dialog.getByText(/Dependabot settings changed/).waitFor()
  assert(await button('Save default', dialog).isDisabled())
  await button('Cancel', dialog).click()
  const previous = await post(path, { scope:'global', revision:changed.revision, mode:'inherit' })
  await expect(invoices, 'Off', 'Suggested')
  // During the POST, after the last client-side freshness check, let a
  // second tab change the reviewed roster. The host must refuse the lead.
  await button('Set lead').click()
  await pickModel(dialog, 'maintenance')
  await dialog.getByLabel('Reasoning effort').selectOption('high')
  await page.route(origin + '/api/maintenance', async route => {
    assert.equal(route.request().method(), 'POST')
    assert.equal(route.request().postDataJSON().roster_revision, previous.revision)
    await post(path, { scope:'global', revision:previous.revision, mode:'off' })
    await route.fallback()
  }, { times: 1 })
  await act(button('Save lead', dialog), 'lead', 409)
  await page.getByRole('alert').filter({ hasText:/Dependabot settings or project access changed/ }).waitFor()
  const after = await (await page.request.get(path)).json()
  assert.equal(after.lead, null)
  await post(path, { scope:'global', revision:after.revision, mode:'inherit' })
  assert.equal(reads(), 0)
}
async function setup() {
  const remote = await collaborator(browser, repo, owner)
  try {
    await remote.goto('https://subfloor.example.ts.net' + route)
    await button('Environments', remote).waitFor()
    // An admin has it on any device.
    await remote.getByRole('heading', { name: 'Your DEV lead' }).waitFor()
  } finally { await remote.close() }
  await page.goto(origin + '/?project=' + project + '&tab=admin')
  await button('Maintenance').click()
  await calc.getByText('No GitHub repository connected').waitFor()
  await controls(page)
  await shot('off')
  await button('GitHub settings', calc).click()
  await page.getByLabel('GitHub.com repository').waitFor()
  await post(endpoint + '/github', { repository, revision: 0, ci: 'off', required: [] })
  await defaults()
  await page.goto(origin + route)
  await button('Change mode · Off', calc).click()
  assert(await picker.locator('option[value=prepare]').isDisabled())
  await picker.selectOption('track')
  await controls(page)
  await dialog.getByRole('tooltip').filter({ hasText: 'Set up dev environment for Live drive' }).waitFor()
  await button('Open Admin', dialog).click()
  await button('Back to draft').click()
  assert.equal(await picker.inputValue(), 'track')
  await dialog.getByText(/No model calls/).waitFor()
  await shot('track')
  await act(button('Save mode', dialog), 'set')
  await mode(invoices, 'track')
  assert.equal(reads(), 0)
  await sync(invoices)
  await invoices.getByText(/No open Dependabot items/).waitFor()
  await sync()
  await alert.getByText('minimist').waitFor()
  assert.equal(await button('Prepare fix').count(), 0)
  assert.equal(await pickup.count(), 0)
  assert.equal(await calc.getByRole('link', {name:'Alert #17 · minimist (npm)', exact:true}).getAttribute('href'),
    'https://github.com/' + repository + '/security/dependabot/17')
  assert.equal(await calc.getByRole('link', {name:'PR #42 · ' + repository, exact:true}).getAttribute('href'),
    'https://github.com/' + repository + '/pull/42')
  assert.doesNotMatch(await calc.innerText(), /PR #43/)
  await calc.getByText('No patch listed').waitFor()
  await page.reload()
  await button('Reload').click()
  await shot('tracking')
  assert.equal(reads(), 4)
  console.log('✓ Local owner only, disconnected and off states, two-project tracking, source links, local reload')
}
async function settings() {
  await button('Set lead').click()
  const provider = dialog.getByLabel('Provider')
  const effort = dialog.getByLabel('Reasoning effort')
  const save = button('Save lead', dialog)
  assert.deepEqual(await provider.locator('option').allTextContents(), ['Codex', 'Claude Code'])
  assert(await save.isDisabled())
  await provider.selectOption('claude')
  await pickModel(dialog, 'sonnet')
  // The fixture CLI reports low, medium and high for sonnet; the effort list follows the model.
  await effort.selectOption('high')
  await provider.selectOption('codex')
  assert.equal(await modelValue(dialog), '')
  await pickModel(dialog, '--bad')
  await effort.selectOption('high')
  assert(await save.isDisabled())
  await pickModel(dialog, 'maintenance')
  assert(await save.isDisabled())
  await effort.selectOption('high')
  await button('Add fallback', dialog).click()
  assert(await save.isDisabled())
  await pickModel(dialog, 'sonnet', { fallback: true })
  await dialog.getByLabel('Fallback effort').selectOption('high')
  await shot('lead')
  const { revision: roster_revision } = await (await page.request.get(origin + '/api/maintenance/defaults')).json()
  await act(save, 'lead')
  assert.deepEqual(posts.at(-1), { revision: 0, roster_revision, lead: { provider:'codex', model:'maintenance', effort:'high',
    fallback: { provider:'claude', model:'sonnet', effort:'high', allow_unknown:true, more: [] } } })
  await page.reload()
  await page.getByText('Codex · maintenance · high effort').waitFor()
  await button('Change mode · Track only', invoices).click()
  assert(await picker.locator('option[value=prepare]').isDisabled())
  await button('Cancel', dialog).click()
  await button('Change mode · Track only', calc).click()
  assert(await picker.locator('option[value=drive]').isDisabled())
  await picker.selectOption('prepare')
  await page.setViewportSize(phone)
  await shot('mode-phone')
  await act(button('Save mode', dialog), 'set')
  await pickup.waitFor()
  assert(await pickup.isEnabled())
  await alert.getByText('Waits for PR #42, which may already update this package').waitFor()
  await shot('phone')
  await page.setViewportSize({width:320,height:710})
  await shot()
  await button('Prepare fix', alert).click()
  assert(await confirm.isDisabled())
  await shot('prepare-small')
  const overlap = dialog.getByRole('checkbox')
  await overlap.check()
  assert.equal(await dialog.locator('.help-link').count(), 0)
  assert(await overlap.isChecked())
  await page.setViewportSize(phone)
  await shot('overlap-phone')
  await button('Cancel', dialog).click()
  assert.equal(reads(), 4)
  upstream('partial', pulls)
  await sync()
  await calc.getByText(/Alerts · incomplete/).waitFor()
  await calc.getByText(/PRs · complete/).waitFor()
  assert.equal(await button('Prepare fix', calc).count(), 0)
  await alert.getByText(/Last checked/).waitFor()
  await shot('incomplete-phone')
  upstream(alerts, pulls)
  await sync()
  await button('Prepare fix', alert).click()
  await overlap.check()
  // The bot pushed to that pull request meanwhile.
  upstream(alerts, pulls.map(p => ({ ...p, head: { ...p.head, sha: 'd'.repeat(40) } })))
  await act(confirm, 'prepare', 409)
  await page.getByRole('alert').getByText(/changed/).waitFor()
  assert.equal(reads(), 10)
  // One on another package holds nothing back.
  upstream(alerts, pulls.map(p => ({ ...p, head: { ...p.head, ref: 'dependabot/npm_and_yarn/left-pad-1.3.0' } })))
  await sync()
  assert.equal(await alert.getByText(/Waits for PR/).count(), 0)
  console.log('✓ Explicit lead and effort, target requirements, overlap check, incomplete results, changed PR refusal')
}
async function prepare() {
  await page.setViewportSize(desktop)
  await post(origin + '/api/preferences', {theme:'Light'})
  await page.locator('[data-theme=Light]').first().waitFor()
  await shot('conflict-light')
  await button('Prepare fix', alert).click()
  await dialog.getByText(/one paid, reviewed Build on committed HEAD/).waitFor()
  await dialog.getByText(/maintenance · high effort · Then .*sonnet/i).waitFor()
  await shot('confirm-light')
  const dashboard = await act(confirm, 'prepare')
  const item = dashboard.projects.find(p => p.id === project).items.find(i => i.number === 17)
  assert(item.run_id)
  assert.equal(posts.at(-1).item, item.id)
  await alert.getByText('Ready for integration').waitFor({timeout:30000})
  const evidence = alert.getByRole('link',{name:'View evidence'})
  assert.equal(await evidence.innerText(), 'View evidence · Quick fix #' + item.work_ref.number + ' · Dependabot alert #17 · minimist (npm)')
  const url = new URL(await evidence.getAttribute('href'),origin)
  assert.equal(url.searchParams.get('project'), project)
  assert.equal(url.searchParams.get('conversation'), item.conversation_id)
  assert.equal(url.searchParams.get('review'), item.run_id)
  await shot('integration-light')
  await evidence.click()
  await button('Git handoff').waitFor()
  await page.goBack()
  await alert.getByText('Ready for integration').waitFor()
  assert.equal(reads(), 16)
  console.log('✓ One reviewed Build, private evidence with Git handoff, explicit integration step')
}
async function pickupOne() {
  await page.setViewportSize(phone)
  upstream([...alerts, extra], [])
  await pickup.click()
  await dialog.getByText(/highest severity/).waitFor()
  await shot('pickup-phone-light')
  let attempts = 0
  await page.route(endpoint + '/maintenance', async route => {
    attempts++
    const response = await route.fetch()
    assert(response.ok(), await response.text())
    await route.abort()
  })
  await button('Sync and pick up one', dialog).click()
  await page.getByRole('alert').getByText(/Couldn’t confirm/).waitFor()
  const picked = calc.getByRole('listitem').filter({ hasText: 'Alert #23' })
  await picked.getByText('Ready for integration').waitFor({timeout:30000})
  await page.reload()
  await picked.getByText('Ready for integration').waitFor()
  assert.equal(attempts, 1)
  await page.unroute(endpoint + '/maintenance')
  await alert.scrollIntoViewIfNeeded()
  await shot('integration-phone-light')
  await pickup.click()
  await act(button('Sync and pick up one', dialog), 'pickup')
  await calc.getByText(/No new fix/).waitFor()
  assert.equal(reads(), 22)
  upstream('partial', [])
  await sync()
  await picked.getByText('Recheck before integration').waitFor()
  assert.equal(await calc.getByText('Ready for integration').count(), 0)
  upstream([...alerts, extra], [])
  await sync()
  await picked.getByText('Ready for integration').waitFor()
  await page.getByRole('searchbox').fill('component')
  assert.equal(await invoices.count(), 0)
  await button('Clear search').click()
  await page.getByLabel('Filter projects').selectOption('integration')
  assert.equal(await invoices.count(), 0)
  await page.getByLabel('Filter projects').selectOption('')
  await button('Change mode · Reviewed fixes', calc).click()
  const settings = await (await page.request.get(endpoint + '/github')).json()
  await post(endpoint + '/github', { repository:'', revision:settings.revision, ci:'off', required:[] })
  await dialog.getByText(/Settings or items changed/).waitFor()
  assert(await button('Save mode').isDisabled())
  await button('Cancel', dialog).click()
  await calc.getByText('No GitHub repository connected').waitFor()
  assert.doesNotMatch(await calc.innerText(), /minimist|component/)
  await mode(invoices, 'off')
  const ids = posts.filter(p => p.operation).map(p => p.request_id)
  assert(ids.every(id => /^[\da-f-]{36}$/.test(id)))
  assert.equal(new Set(ids).size, ids.length)
  assert.equal(reads(), 26)
  console.log('✓ No automatic retry after a lost response, search, filters and live invalidation on disconnect')
}
try {
  await setup()
  await settings()
  await prepare()
  await pickupOne()
  assert.deepEqual(issues, [])
} catch (error) {
  console.error(page.url(), issues, (await page.locator('body').innerText()).slice(-1200))
  throw error
} finally {
  await browser.close()
}
