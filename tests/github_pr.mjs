// Driven by integration.py --github-ui. All GitHub reads use the local fixture CLI.
import { strict as assert } from 'node:assert'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { collaborator } from './sharing.mjs'
import { launch } from './page.mjs'
const [port, phase, payload] = process.argv.slice(2)
const { project, repo, owner, build, direct, run, head } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const url = origin + '/?project=' + project
const repository = 'example/calculator'
const log = join(dirname(repo), 'github.log')
// GitHub reads only. The drawer's GET /api/attention also runs `gh auth status`
// (a local sign-in check, logged as "github.com") on its own schedule.
const reads = () => existsSync(log) ? readFileSync(log, 'utf8').split('\n').filter(l => l && l !== 'github.com') : []
const browser = await launch()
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
const field = page.getByLabel('GitHub.com repository')
const connect = button('Connect repository')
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
}
async function settings() {
  await review(direct)
  assert.equal(await button('Git handoff').count(), 0)
  assert(!requests.some(r => /assets\/(GitHandoff|GitHub)/.test(r)))
  await open(build)
  await page.goto(url + '&tab=settings&settings=github')
  await field.waitFor()
  await page.getByText('Project CI · Off').waitFor()
  assert.equal(await button('Open Maintenance').count(), 0)
  for (const bad of ['https://github.com/x/y', 'x/..', 'a--b/c', 'org/repo#42']) {
    await field.fill(bad)
    assert(await connect.isDisabled())
  }
  await field.fill(repository)
  await page.getByText('https://github.com/' + repository).waitFor()
  await page.getByText(/All members reach private PRs via the server owner’s account/).waitFor()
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
    await remote.getByText('Add a check by name').click()
    await remote.getByLabel('GitHub Actions job').fill('Tests')
    await button('Add check', remote).click()
    await button('Remove Tests · Check · App 15368', remote).waitFor()
    assert(await button('Save project CI', remote).isEnabled())
    await shot('remote-admin', remote)
  } finally { await remote.close() }
  assert.equal(reads().length, 0)
  console.log('✓ Off by default, explicit repository access, admin controls and no automatic CLI activity')
}
async function choose() {
  await page.goto(url + '&tab=settings&settings=github')
  await button('Required').click()
  await button('Require Lint · Status · Creator 24').waitFor()
  await button('Require Tests · Check · App 15368').click()
  await button('Remove Tests · Check · App 15368').waitFor()
  assert.equal(await button('Require Tests · Check · App 15368').count(), 0)
  assert.equal(await page.getByText('Add a check by name').count(), 0)
  await shot('select')
  await page.setViewportSize({ width: 320, height: 720 })
  await shot()
  // Another admin requires a check in the moment of saving: both are required.
  const api = new URL(url).origin + '/api/projects/' + project + '/github'
  let other = true
  await page.route(api, async route => {
    if (other && route.request().method() === 'GET') {
      other = false
      const { revision, repository } = await (await page.request.get(api)).json()
      const saved = await page.request.post(api, { data: { revision, repository, ci: 'required',
        required: [{ source: 'status', name: 'Lint', issuer: 24 }] } })
      assert(saved.ok(), await saved.text())
    }
    await route.fallback()
  })
  await button('Save project CI').click()
  await page.getByText('Project CI saved.').waitFor()
  await page.unroute(api)
  const { revision, repository: repo, required } = await (await page.request.get(api)).json()
  assert.deepEqual(required.map(check => check.name).toSorted(), ['Lint', 'Tests'])
  assert((await page.request.post(api, { data: { revision, repository: repo, ci: 'required', required: required.filter(c => c.name === 'Tests') } })).ok())
  assert.equal(reads().length, 0)
  console.log('✓ Required checks are chosen from those seen on GitHub')
}
async function saved() {
  await open(run)
  const receipt = dialog.getByRole('region', { name: 'PR #42' })
  const link = receipt.getByRole('link', { name: 'PR #42 · ' + repository })
  assert.equal(await link.getAttribute('href'), 'https://github.com/' + repository + '/pull/42')
  assert.equal(await link.getAttribute('rel'), 'noopener noreferrer')
  await receipt.getByText(/matched the approved result/).waitFor()
  await receipt.getByText(head, { exact: true }).waitFor()
  assert.equal(await receipt.getByText('success', { exact: true }).count(), 2)
  assert.equal(await dialog.locator('input, textarea, select').count(), 0)
  await shot('saved')
  await page.setViewportSize({ width: 320, height: 720 })
  await shot()
  await open(build)
  assert.equal(await dialog.getByRole('region', { name: 'PR #42' }).count(), 0)
  await page.setViewportSize(desktop)
  await page.goto(url + '&tab=settings&settings=github')
  await button('Disconnect repository').click()
  await page.getByText(/deletes all saved PR snapshots/).waitFor()
  await button('Confirm disconnect').click()
  await page.getByText('Repository disconnected.').waitFor()
  await open(run)
  assert.equal(await dialog.getByRole('region', { name: 'PR #42' }).count(), 0)
  assert.equal(reads().length, 0)
  console.log('✓ A PR read in an earlier release stays readable until the repository is disconnected')
}
try {
  await ({ settings, choose, saved })[phase]()
  assert.deepEqual(issues, [])
  assert(!requests.some(r => r.endsWith('/connections')))
} catch (error) {
  console.error(page.url(), issues, (await page.locator('body').innerText()).slice(-900))
  throw error
} finally {
  await browser.close()
}
