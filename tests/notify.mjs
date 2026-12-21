// Driven by integration.py --notify-ui. All remote pages use the private fixture socket.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { collaborator } from './sharing.mjs'
import { openHelp } from './help.mjs'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, payload] = process.argv.slice(2)
const { project, repo, owner, member, revision, click, run, conversation } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const admin = '/?project=' + project + '&tab=admin&admin=Maintenance'
const endpoint = origin + '/api/projects/' + project
const setting = endpoint + '/maintenance/notify'
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu',
  '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'] })
const desktop = { width: 1366, height: 900 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop, serviceWorkers: 'block' })
page.setDefaultTimeout(7500)
const issues = []
const posts = []
page.on('pageerror', e => issues.push(e.name))
await page.route('**/*', route => {
  const request = route.request()
  const url = new URL(request.url())
  if (url.origin !== origin || /\/(connections|models\/refresh)$/.test(url.pathname)) {
    issues.push('Unexpected request')
    return route.abort()
  }
  if (request.url() === setting) posts.push(request.postDataJSON())
  return route.continue()
})
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const projectRow = page.getByRole('article', { name: 'Calculator' })
const alerts = projectRow.locator('details').filter({ hasText: 'Private ntfy alerts' })
const summary = alerts.locator('summary')
const enable = button('Turn on alerts', alerts)
async function shot(name, view = page) {
  await view.evaluate(() => document.fonts.ready)
  const overflow = await view.locator('body, main, .page-body, article, details, summary, .review')
    .evaluateAll(rows => rows.some(el => el.scrollWidth > el.clientWidth + 1))
  assert(!overflow)
  assert(!/PRIVATE_|SF_NTFY_CONFIG/.test(await view.locator('body').innerText()))
  if (name && process.env.SF_SCREENSHOTS) {
    await view.mouse.move(0, 0)
    await view.screenshot({path: process.env.SF_SCREENSHOTS + '/notify-' + name + '.png', animations: 'disabled'})
  }
}
async function post(path, data) {
  const result = await page.request.post(path, { data })
  assert(result.ok())
}
async function pickup(result) {
  await button('Pick up one', projectRow).click()
  await button('Sync and pick up one').click()
  await summary.getByText(result, {exact: true}).waitFor({timeout: 30000})
}
async function optIn() {
  await summary.getByText('Off').waitFor()
  assert.equal(await page.locator('summary').filter({hasText: 'Private ntfy alerts'}).count(), 1)
  await summary.click()
  await alerts.getByText(/ntfy readers see status, hostname and run ID/).waitFor()
  await alerts.getByText(/marked “Needs my deployment”/).waitFor()
  const guide = await openHelp(page, alerts.getByRole('link', {name:'How to set up ntfy'}), 'delivery.html#get-a-private-ntfy-alert')
  await guide.getByText(/server hostname and an opaque run ID/).waitFor()
  await guide.close()
  assert.equal(await alerts.locator('input,textarea,select').count(), 0)
  await shot('opt-in-dark')
  await page.setViewportSize({width:320,height:710})
  await shot()
  // A stale setting must never show a raw remote error or trigger another POST.
  await page.route(setting, route => route.fulfill({ status:409, json:{error:'PRIVATE_ERROR'} }), {times:1})
  await enable.click()
  await page.getByRole('alert').getByText(/Alert settings changed/).waitFor()
  await shot()
  await page.reload()
  await summary.click()
  // The host commits, then the reply gets lost. Reconcile from local records.
  await page.route(setting, async route => {
    posts.push(route.request().postDataJSON())
    assert((await route.fetch()).ok())
    await route.abort()
  }, {times:1})
  await enable.click()
  await page.getByRole('alert').getByText(/Couldn’t confirm/).waitFor()
  await summary.getByText('On').waitFor()
  await page.reload()
  await summary.getByText('On').waitFor()
  assert.deepEqual(posts, [{enabled:true, revision}])
  await page.setViewportSize(desktop)
  await pickup('Accepted by ntfy')
  await summary.click()
  await alerts.getByText(/Phone delivery unconfirmed/).waitFor()
  assert(await summary.locator('time').getAttribute('datetime'))
  await shot('accepted-dark')
  console.log('✓ Private opt-in, stale and lost replies, one acknowledged publish')
}
async function follow(blocked) {
  assert.equal(click, 'https://subfloor.example.ts.net/?review=' + run)
  for (const login of [owner, member]) {
    const remote = await collaborator(browser, repo, login)
    remote.on('pageerror', e => issues.push(e.name))
    remote.on('request', r => {
      if (/\/api\/maintenance|\/maintenance\/notify|\/assets\/Maintenance-/.test(r.url())) issues.push('Remote settings')
    })
    try {
      await remote.goto(click)
      if (login === member) {
        await remote.getByText(/review or output is unavailable/).waitFor()
        assert.equal(await remote.getByLabel('Select run').count(), 0)
        continue
      }
      await remote.getByRole('heading', {name:'Build review'}).waitFor()
      assert.equal(await remote.getByLabel('Select run').inputValue(), run)
      const current = new URL(remote.url()).searchParams
      assert.equal(current.get('project'), project)
      assert.equal(current.get('conversation'), conversation)
      assert.equal(await button('Git handoff', remote).count(), blocked ? 0 : 1)
      await remote.getByText(blocked ? 'Blocked' : 'Review approved', {exact:true}).first().waitFor()
      await shot(blocked ? 'blocked-phone-light' : 'integration-phone-dark', remote)
      await remote.goto('https://subfloor.example.ts.net' + admin)
      await button('Environments', remote).waitFor()
      assert.equal(await button('Maintenance', remote).count(), 0)
    } finally { await remote.close() }
  }
  console.log('✓ Phone tap selects the exact private review, no settings or member access')
}
async function failedCheck() {
  await post(origin + '/api/preferences', {theme:'Light'})
  const path = endpoint + '/environments'
  const target = (await (await page.request.get(path)).json()).environments.find(e => e.active)
  await post(path, {action:'configure', id:target.id, revision:target.settings_revision, verify:'exit 1',
    activate:true, packs:[], live_drive:''})
  await page.goto(origin + admin)
  await pickup('Unconfirmed')
  await summary.click()
  await alerts.getByText(/won’t retry/).waitFor()
  await projectRow.getByText('Needs attention').waitFor()
  await shot('unconfirmed-light')
  await page.setViewportSize(phone)
  await projectRow.evaluate(el => el.scrollIntoView({block:'start'}))
  await shot('unconfirmed-phone-light')
  await projectRow.getByRole('button', {name:/Change mode/}).click()
  await page.getByLabel('Maintenance mode').selectOption('track')
  await page.getByText(/turns off ntfy alerts/).waitFor()
  await button('Cancel').click()
  assert.equal(posts.length, 0)
}
async function turnOff() {
  await page.setViewportSize(phone)
  await summary.getByText('Paused').waitFor()
  await summary.click()
  await alerts.getByText(/profile and Tailscale pairing/).waitFor()
  await projectRow.evaluate(el => el.scrollIntoView({block:'start'}))
  await shot('paused-phone-light')
  await button('Turn off alerts', alerts).click()
  await summary.getByText('Off').waitFor()
  await summary.click()
  assert.equal(await enable.count(), 0)
  assert.equal(posts.length, 1)
  assert.equal(posts[0].enabled, false)
  await projectRow.getByRole('listitem').filter({hasText:'Alert #18'}).getByRole('link',{name:'View evidence'}).click()
  await page.getByRole('heading', {name:'Build review'}).waitFor()
  assert.equal(await page.getByLabel('Select run').inputValue(), run)
  console.log('✓ Missing profile, local disable and direct evidence after unconfirmed publish')
}
try {
  if (phase !== 'enable') await follow(phase === 'paused')
  await page.goto(origin + admin)
  if (phase === 'enable') await optIn()
  else if (phase === 'blocked') await failedCheck()
  else if (phase === 'paused') await turnOff()
  else assert.fail()
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
