// Driven by integration.py --github-ui. All GitHub reads use the local fixture CLI.
import { strict as assert } from 'node:assert'
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { collaborator } from './sharing.mjs'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, repo, owner, build, direct, run, tree, base, head, scenario } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const url = origin + '/?project=' + project
const repository = 'example/calculator'
const log = join(dirname(scenario), 'github.log')
// GitHub reads only. The drawer's GET /api/attention also runs `gh auth status`
// (a local sign-in check, logged as "github.com") on its own schedule.
const reads = () => existsSync(log) ? readFileSync(log, 'utf8').split('\n').filter(l => l && l !== 'github.com') : []
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const desktop = { width: 1366, height: 900 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop })
page.setDefaultTimeout(7500)
const issues = []
const requests = []
page.on('pageerror', e => issues.push(e.message))
page.on('request', r => requests.push(r.url()))
await page.route('**/*', route => {
  const request = route.request()
  if (new URL(request.url()).origin === origin) return route.continue()
  issues.push(request.url())
  return route.abort()
})
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const dialog = page.getByRole('dialog', { name: 'Git handoff' })
const ready = dialog.getByText(/^Handoff ready as of/)
const stale = dialog.getByText(/^Outdated snapshot/)
const pr = dialog.getByLabel('PR number')
const field = page.getByLabel('GitHub.com repository')
const connect = button('Connect repository')
const check = button('Check PR')
const refresh = button('Refresh PR')
async function shot(name, tab = page) {
  await tab.evaluate(() => document.fonts.ready)
  const overflow = await tab.locator('body, main, .page-body, dialog, dialog .body, .segments, .record, .fields, .block')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  assert.doesNotMatch(await tab.locator('body').innerText(), /PRIVATE_/)
  if (name && process.env.SF_SCREENSHOTS) {
    await tab.mouse.move(0, 0)
    await tab.screenshot({path: process.env.SF_SCREENSHOTS + '/github-' + name + '.png', animations: 'disabled'})
  }
}
async function review(id) {
  await page.goto(url + '&review=' + id)
  await page.getByRole('link', { name: 'Download patch' }).waitFor()
}
async function open(id) {
  await review(id)
  await button('Git handoff').click()
  await dialog.getByRole('link', { name: 'Download bundle' }).waitFor()
  await button('Existing PR').click()
}
async function read(test, click = refresh) {
  rmSync(join(dirname(scenario), 'second'), { force: true })
  writeFileSync(scenario, JSON.stringify({ tree, base, case: test }))
  const response = page.waitForResponse(r => r.url().endsWith('/runs/' + run + '/github') && r.request().method() === 'POST')
  await click.click()
  assert((await response).ok())
  await refresh.waitFor()
}
async function settings() {
  await review(direct)
  assert.equal(await button('Git handoff').count(), 0)
  assert(!requests.some(r => /assets\/(GitHandoff|GitHub)/.test(r)))
  await open(build)
  await dialog.getByText('GitHub is off for this project').waitFor()
  await button('GitHub settings').click()
  await field.waitFor()
  await page.getByText('Project CI · Off').waitFor()
  assert.equal(await button('Open Maintenance').count(), 0)
  for (const bad of ['https://github.com/x/y', 'x/..', 'a--b/c', 'org/repo#42']) {
    await field.fill(bad)
    assert(await connect.isDisabled())
  }
  await field.fill(repository)
  await page.getByText('https://github.com/' + repository).waitFor()
  await page.getByText(/All members can check private PRs via the server owner’s account/).waitFor()
  await shot('connect')
  await page.setViewportSize(phone)
  await shot('connect-phone')
  await connect.click()
  await page.getByText('Repository connected. CI is off.').waitFor()
  assert.equal(await button('Off').getAttribute('aria-pressed'), 'true')
  await shot('off-phone')
  await button('Open Maintenance').click()
  await page.getByRole('main', { name: 'Maintenance' }).waitFor()
  assert.equal(new URL(page.url()).searchParams.get('admin'), 'Maintenance')
  const remote = await collaborator(browser, repo, owner)
  try {
    await remote.goto('https://subfloor.example.ts.net/?project=' + project + '&tab=settings&settings=github')
    await remote.getByText(/Only the server owner/).waitFor()
    assert.equal(await button('Disconnect repository', remote).count(), 0)
    assert.equal(await button('Open Maintenance', remote).count(), 0)
    await button('Required', remote).click()
    assert(await button('Save project CI', remote).isDisabled())
    await remote.getByText('Add a check manually').click()
    await remote.getByRole('combobox', { name: 'Source' }).selectOption('status')
    await remote.getByLabel('Creator ID').fill('24')
    await remote.getByLabel('Status context').fill('Lint')
    await button('Add check', remote).click()
    await button('Remove Lint · Status · Creator 24', remote).waitFor()
    assert(await button('Save project CI', remote).isEnabled())
    await shot('remote-admin', remote)
  } finally { await remote.close() }
  assert.equal(reads().length, 0)
  console.log('✓ Off by default, explicit repository access, admin controls and no automatic CLI activity')
}
async function compare() {
  await page.setViewportSize(desktop)
  await open(run)
  await dialog.getByText('Approved round 2').waitFor()
  for (const value of ['0', '1.2', '1e2', '2147483648', '12345678901']) {
    await pr.fill(value)
    assert(await check.isDisabled())
  }
  await pr.fill('42')
  await shot('number')
  assert.equal(await dialog.locator('.help-link').count(), 0)
  assert.equal(await pr.inputValue(), '42')
  assert.equal(reads().length, 0)
  await read('success', check)
  await ready.waitFor()
  for (const sha of [tree, base, head]) await dialog.getByText(sha, { exact: true }).waitFor()
  const link = dialog.getByRole('link', { name: 'PR #42 · ' + repository })
  assert.equal(await link.getAttribute('href'), 'https://github.com/' + repository + '/pull/42')
  assert.equal(await link.getAttribute('rel'), 'noopener noreferrer')
  const off = reads().join('\n')
  assert.equal(off.trim().split('\n').length, 3)
  assert.doesNotMatch(off, /check-runs|statuses/)
  await shot('match')
  await open(build)
  await pr.waitFor()
  assert.equal(await ready.count(), 0)
  await open(run)
  await ready.waitFor()
  assert.equal(reads().join('\n'), off)
  const endpoint = '**/api/runs/' + run + '/github'
  await page.route(endpoint, route => route.request().method() === 'POST' ? route.abort() : route.fallback())
  await refresh.click()
  await dialog.getByRole('alert').waitFor()
  await page.unroute(endpoint)
  assert.equal(await ready.count(), 0)
  await button('Reload saved result').click()
  await stale.waitFor()
  assert.equal(await ready.count(), 0)
  await read('success')
  await ready.waitFor()
  await button('Edit project CI').click()
  await button('Advisory').click()
  await button('Save project CI').click()
  await stale.waitFor()
  assert.equal(await ready.count(), 0)
  await read('failure')
  await ready.waitFor()
  await dialog.getByText('failure', { exact: true }).waitFor()
  await shot('advisory')
  await button('Edit project CI').click()
  await button('Required').click()
  await button('Require Tests · Check · App 15368').click()
  await dialog.getByText(/invalidates PR and integration checks and queued or running fixes/).waitFor()
  await shot('select')
  await button('Save project CI').click()
  await stale.waitFor()
  await shot('stale')
  console.log('✓ Final approved tree, head and base, refresh on demand, saved snapshot, advisory failures and exact check selection')
}
async function decisions() {
  await page.setViewportSize(phone)
  for (const test of ['pending', 'missing', 'ambiguous', 'failure', 'incomplete']) {
    await read(test)
    await dialog.getByText(/Required checks unresolved/).waitFor()
    await dialog.getByText(test === 'incomplete' ? 'unknown' : test, { exact: true }).waitFor()
    assert.equal(await ready.count(), 0)
    await shot(test + '-phone')
  }
  await button('Pull request').click()
  assert.equal(await dialog.getByRole('link', {name:'Download bundle'}).getAttribute('href'), '/api/runs/' + run + '/bundle')
  await button('Existing PR').click()
  await read('lint')
  await ready.waitFor()
  await dialog.getByText('failure', {exact:true}).waitFor()
  await shot('required-phone')
  await page.setViewportSize({ width: 320, height: 720 })
  await shot()
  await button('Switch PR').click()
  await pr.fill('42')
  assert(await button('Replace and check').isDisabled())
  await pr.fill('17')
  await shot()
  await read('unavailable', button('Replace and check'))
  assert.equal(await ready.count(), 0)
  await dialog.getByText(/Couldn’t verify this PR/).waitFor()
  await dialog.getByText('Previous PR #42 · ' + repository).click()
  await dialog.getByText(head, { exact:true }).waitFor()
  await shot()
  await page.setViewportSize(desktop)
  await shot('previous')
  assert((await page.request.post(origin + '/api/preferences', { data: { theme: 'Light' } })).ok())
  await open(run)
  await page.locator('[data-theme=Light]').first().waitFor()
  await read('success')
  await ready.waitFor()
  await shot('ready-light')
  await page.setViewportSize(phone)
  await shot('ready-light-phone')
  for (const [test, label] of [['moved', /PR base moved/], ['wrong_tree', /files differ/], ['changed', /changed during/]]) {
    await read(test)
    await dialog.getByText(label).waitFor()
    assert.equal(await ready.count(), 0)
    await shot(test + '-light-phone')
  }
  console.log('✓ Required and incidental results, local downloads, replacement and previous proof, moved base, changed head, light and dark')
}
async function revoke() {
  await read('success')
  await ready.waitFor()
  const admin = await browser.newPage({ viewport:desktop })
  try {
    await admin.goto(url + '&tab=settings&settings=github')
    await button('Remove Tests · Check · App 15368', admin).waitFor()
    await shot('settings-light', admin)
    await button('Disconnect repository', admin).click()
    await admin.getByText(/deletes all saved PR snapshots/).waitFor()
    await button('Confirm disconnect', admin).click()
    await admin.getByText('Repository disconnected.').waitFor()
    await dialog.getByText('GitHub is off for this project').waitFor()
    assert.equal(await ready.count(), 0)
    // The local work title mentions "calculator" even without a repository.
    assert(!(await dialog.innerText()).includes(repository))
    assert.doesNotMatch(await dialog.innerText(), /PR #\d+|Previous PR/)
    // Disconnect must clear all project and PR links.
    const external = await dialog.locator('a[href^="https://"]').evaluateAll(links => links.map(link => link.href))
    assert.deepEqual(external, [])
  } finally { await admin.close() }
  console.log('✓ Disconnect in another tab invalidates the displayed result without a page reload')
}
try {
  await settings()
  await compare()
  await decisions()
  await revoke()
  assert.deepEqual(issues, [])
  assert(!requests.some(r => r.endsWith('/connections')))
} catch (error) {
  console.error(page.url(), issues, (await page.locator('body').innerText()).slice(-900))
  throw error
} finally {
  await browser.close()
}
