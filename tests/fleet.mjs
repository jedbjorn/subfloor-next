// Driven by integration.py --fleet-ui. Loopback and the disposable fixture's private socket only.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { collaborator } from './sharing.mjs'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, other, guest, repo, vm, local, live, job } = JSON.parse(payload)
const url = 'http://127.0.0.1:' + port
const projectURL = '/?project=' + project
const serverURL = url + projectURL + '&tab=admin&admin=Server'
const ownerURL = url + projectURL
const guestURL = 'https://subfloor.example.ts.net' + projectURL
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const desktop = { width: 1440, height: 1040 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop })
const draft = await browser.newPage({ viewport: desktop })
const issues = []
for (const tab of [page, draft]) {
  tab.setDefaultTimeout(7500)
  tab.on('pageerror', e => issues.push(e.message))
}
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const machine = (scope = page) => scope.getByRole('article', { name: 'Shared test VM' })
const localCard = page.getByRole('article', { name: 'Local' })
const dialog = page.getByRole('dialog')
const message = tab => tab.getByLabel('Message', { exact: true })
const note = 'Updating the SDK after the current checks finish'
const paths = []
page.on('request', r => paths.push(new URL(r.url()).pathname))
async function post(path, data) {
  const response = await page.request.post(url + '/api/' + path, { data })
  assert(response.ok(), await response.text())
  return response.json()
}
async function shot(name, tab = page) {
  await tab.evaluate(() => document.fonts.ready)
  const overflow = await tab.locator('body, main, .page-body, .record, .page-toolbar, dialog, dialog .body, .composer')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  if (name && process.env.SF_SCREENSHOTS) {
    await tab.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
  }
}
async function counts(name, values, card = machine()) {
  const cells = card.getByRole('row').filter({ hasText: name }).getByRole('cell')
  await cells.first().waitFor()
  assert.deepEqual(await cells.allTextContents(), values.map(String))
}
async function change(name, card = machine()) {
  await button(name, card).click()
  await page.getByRole('dialog', { name }).waitFor()
}
async function confirm(name) {
  await button(name, dialog).click()
  await dialog.waitFor({ state: 'hidden' })
}

try {
  await page.goto(serverURL)
  await counts('All projects', [1, 2, 1])
  await counts('Calculator', [1, 1, 1])
  await counts('Invoices', [0, 1, 0])
  await counts('All projects', [0, 0, 0], localCard)
  await machine().getByText('2 selected for dev').waitFor()
  await page.getByText(/Assignments as of/).waitFor()
  assert.doesNotMatch(await page.getByRole('main').innerText(), /private|Confidential|operator@example|calculator.py/i)
  await controls(page)
  await shot('fleet')
  await page.setViewportSize(phone)
  await page.getByRole('searchbox').fill('Invoices')
  await page.getByLabel('Filter by connection').selectOption('tailscale')
  await counts('Invoices', [0, 1, 0])
  await button('Clear search').click()
  await page.getByRole('searchbox').blur()
  await controls(page)
  await shot('phone-fleet')
  await page.setViewportSize({ width: 320, height: 700 })
  await shot()
  await page.setViewportSize(desktop)

  // Switching to Local retires a legacy shared selection. It still owns work already assigned.
  const path = 'projects/' + other + '/environments'
  const { environments } = await (await page.request.get(url + '/api/' + path)).json()
  const revision = id => environments.find(e => e.id === id).settings_revision
  await post(path, { action: 'configure', activate: true, id: local, revision: revision(local), verify: '', packs: [] })
  const updated = await (await page.request.get(url + '/api/' + path)).json()
  assert(!updated.environments.some(e => e.id === vm))
  assert(updated.boxes.some(e => e.id === vm))
  await button('Refresh counts').click()
  await machine().getByText('1 selected for dev').waitFor()
  await counts('Invoices', [0, 1, 0])
  const former = machine().getByRole('row').filter({ hasText: 'Invoices' })
  assert.doesNotMatch(await former.innerText(), /Selected for dev|Attached|Detached|Add-ons/)
  await change('Edit machine')
  await controls(page)
  await counts('All projects', [1, 2, 1], dialog)
  await dialog.getByText(/invalidate checks/).waitFor()
  await confirm('Cancel')
  assert(!paths.some(path => path.endsWith('/check')))
  console.log('✓ Owner sees totals and project counts across operators, including detached work. Reading counts leaves runners alone.')

  await button('Open VM pool').press('Enter')
  await page.waitForURL(/global=machines/)
  await counts('Calculator', [1, 1, 1])
  await counts('Invoices', [0, 1, 0])
  await shot('pool')
  await page.setViewportSize({ width: 320, height: 700 })
  await shot('pool-small')
  await page.setViewportSize(desktop)
  assert(!paths.some(path => path.endsWith('/check')))

  // Keep the original UUID when retrying an unconfirmed POST during maintenance.
  const attempts = []
  const runs = url + '/api/projects/' + project + '/runs'
  draft.on('request', r => { if (r.url() === runs) attempts.push(r.postDataJSON()) })
  await draft.goto(ownerURL + '&draft=DEV')
  await button('Build', draft).click()
  await message(draft).fill('Cover rounding of line totals')
  await draft.route(runs, route => route.abort(), { times: 2 })
  await button('Send message', draft).click()
  await button('Retry original request', draft).waitFor()
  await change('Pause new work')
  await counts('Calculator', [1, 1, 1], dialog)
  await counts('Invoices', [0, 1, 0], dialog)
  await dialog.getByLabel(/Maintenance note/).fill(note)
  await shot('fleet-pause')
  const [update] = await Promise.all([page.waitForRequest('**/machines/' + vm + '/pause'), confirm('Pause new work')])
  assert.deepEqual(update.postDataJSON(), { paused: true, revision: 1, pause_revision: 1, pause_note: note })
  await machine().getByText(/Accepted work can still run/).waitFor()
  await page.reload()
  await machine().getByText(new RegExp(note)).waitFor()
  await counts('All projects', [1, 2, 1])
  await post('preferences', { theme: 'Light' })
  await page.locator('[data-theme=Light]').first().waitFor()
  await shot('fleet-paused-light')
  await page.setViewportSize(phone)
  await page.getByLabel('Filter by connection').selectOption('tailscale')
  await shot('phone-fleet-paused-light')
  await page.setViewportSize(desktop)
  await button('Retry original request', draft).click()
  await draft.getByText(/is paused for maintenance/).first().waitFor()
  assert.equal(attempts.length, 3)
  assert.deepEqual(attempts[2], attempts[0])
  assert.equal(await message(draft).inputValue(), 'Cover rounding of line totals')
  assert(await button('Send message', draft).isDisabled())
  await button('Sprints', draft).click()
  await button('Start sprint', draft).click()
  const launch = draft.getByRole('dialog')
  await launch.getByText(/New sprints cannot start/).waitFor()
  await launch.getByLabel('Acceptance criteria').fill('Add two line totals.')
  assert(await button('Start sprint', launch).isDisabled())
  await button('Cancel', launch).click()
  await button('Chats', draft).click()
  await button('Ask', draft).click()
  assert(await button('Send message', draft).isEnabled())
  await draft.locator('.rail').getByRole('button', { name: /^ADM\b/ }).click()
  await message(draft).fill('Which check is saved?')
  assert(await button('Send message', draft).isEnabled())
  await draft.goto(ownerURL + '&conversation=' + live)
  await message(draft).fill('finish now')
  await button('Steer agent', draft).click()
  await draft.getByText(/Applied finish now/).first().waitFor({ timeout: 15000 })
  await post('jobs/' + job + '/kill', {})
  console.log('✓ Maintenance survives reload. Fresh launches stop, retries keep their request IDs, Ask and ADM stay available and live steering succeeds.')

  const member = await collaborator(browser, repo, guest)
  const privatePaths = []
  member.on('pageerror', e => issues.push(e.message))
  member.on('request', r => privatePaths.push(new URL(r.url()).pathname))
  await member.goto(guestURL + '&draft=DEV')
  await button('Build', member).click()
  await message(member).fill('Check the new totals')
  await member.getByText(/paused for maintenance/).waitFor()
  assert(await button('Send message', member).isDisabled())
  assert(!(await member.locator('body').innerText()).includes(note))
  await shot('phone-fleet-member', member)
  await member.goto(guestURL + '&global=machines')
  await member.getByText(/Only project admins and the server owner/).waitFor()
  assert.equal(await button('VM pool', member).count(), 0)
  assert.equal(await button('Dependabot', member).count(), 0)
  assert.equal(await machine(member).count(), 0)
  await post('projects/' + project + '/members', { login: guest, role: 'admin' })
  await member.goto(guestURL + '&tab=admin&admin=Server')
  const env = machine(member)
  await env.getByText(new RegExp(note)).waitFor()
  await env.getByText('Available', {exact: true}).waitFor()
  await env.getByText('Setup ready', {exact: true}).waitFor()
  assert.equal(await button('Server', member).count(), 0)
  assert.equal(await button('Resume', member).count(), 0)
  assert(!privatePaths.some(path => path.includes('/api/machines')))
  assert.doesNotMatch(await member.locator('main').innerText(), /Invoices|runner-fixture|private-command|In flight|Follow-ups/)
  await shot('phone-fleet-admin', member)
  await button('Configure', env).click()
  await member.getByRole('dialog').getByText(new RegExp(note)).waitFor()
  await button('Cancel', member.getByRole('dialog')).click()
  await member.goto(guestURL + '&global=machines')
  await machine(member).waitFor()
  await button('Environments for Calculator', member).waitFor()
  assert.equal(await button('Resume', member).count(), 0)
  assert(!privatePaths.some(path => path.includes('/api/machines')))
  assert.doesNotMatch(await member.locator('main').innerText(), /Invoices|runner-fixture|private-command|In flight|Follow-ups/)
  await shot('pool-phone-admin', member)
  await button('Dependabot', member).press('Enter')
  await member.getByRole('article', { name: 'Calculator' }).waitFor()
  assert.doesNotMatch(await member.locator('main').innerText(), /Invoices/)
  await shot('dependabot-phone-admin', member)
  await member.close()
  console.log('✓ A member sees the maintenance reason. A project admin sees the note and can configure the target without accessing fleet data.')

  // The queued jobs can finish after the page reads its timestamped snapshot.
  for (let attempt = 0; attempt < 30; attempt++) {
    const [res] = await Promise.all([page.waitForResponse('**/api/machines'), button('Refresh counts').click()])
    const target = (await res.json()).machines.find(m => m.id === vm)
    if (!target.in_flight && !target.queued && !target.follow_ups) break
    await new Promise(resolve => setTimeout(resolve, 350))
  }
  await machine().getByText(/No outstanding Subfloor assignments/).waitFor()
  await counts('All projects', [0, 0, 0])
  assert.equal(await former.count(), 0)
  await shot('fleet-drained-light')
  await change('Resume')
  await confirm('Resume')
  await button('Pause new work', machine()).waitFor()
  assert(!(await machine().innerText()).includes(note))
  await draft.goto(ownerURL + '&draft=DEV')
  await button('Build', draft).click()
  await message(draft).fill('A new build after maintenance')
  assert(await button('Send message', draft).isEnabled())

  // Another owner session changed this machine after the dialog opened.
  await page.getByLabel('Filter by connection').selectOption('local')
  await change('Pause new work', localCard)
  await post('machines/' + local + '/pause', { paused: true, pause_note: 'Newer note', revision: 1, pause_revision: 1 })
  await button('Pause new work', dialog).click()
  await dialog.getByRole('alert').waitFor()
  assert(await button('Pause new work', dialog).isDisabled())
  await confirm('Cancel')
  await localCard.getByText(/Newer note/).waitFor()
  await change('Resume', localCard)
  await confirm('Resume')
  await button('Pause new work', localCard).waitFor()
  assert.deepEqual(issues, [])
  console.log('✓ Resume clears the note, restores builds and leaves stale changes blocked, including on Local.')
} catch (error) {
  console.error(page.url(), issues)
  for (const tab of [page, draft]) console.error((await tab.locator('body').innerText()).slice(-900))
  throw error
} finally {
  await browser.close()
}
