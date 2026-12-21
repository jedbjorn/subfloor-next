// Driven by integration.py --event-intake-ui. Only the private fixtures receive requests.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { collaborator } from './sharing.mjs'
import { openHelp } from './help.mjs'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, payload] = process.argv.slice(2)
const { project, repo, owner, member, repository, repoId, installation, revision, run, conversation } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const admin = '/?project=' + project + '&tab=admin&admin=Maintenance'
const endpoint = origin + '/api/projects/' + project + '/maintenance/events'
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
await page.route('**/*', async route => {
  const request = route.request()
  const url = new URL(request.url())
  if (url.origin !== origin || /\/(connections|models\/refresh|maintenance\/import)$/.test(url.pathname)) {
    issues.push('Unexpected request')
    return route.abort()
  }
  if (request.url() === endpoint) posts.push(request.postDataJSON())
  return route.continue()
})
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const calc = page.getByRole('article', { name: 'Calculator' })
const events = calc.locator('details').filter({ hasText: 'GitHub events' })
const summary = events.locator('summary')
const receipt = calc.getByRole('status').filter({ hasText: 'Last import' })
const label = name => summary.getByText(name, { exact: true }).waitFor()
const id = events.getByLabel('Repository ID')
const action = events.getByLabel('On import')
const enable = button('Turn on events', events)
const disable = button('Turn off events', events)
const filter = page.getByLabel('Filter projects')
const dialog = page.getByRole('dialog')
const alert = page.getByRole('alert')

async function shot(name, view = page) {
  await view.evaluate(() => document.fonts.ready)
  const overflow = await view.locator('body, main, .page-body, article, details, summary, .receipt, .review, .fields')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.tagName))
  assert.deepEqual(overflow, [])
  assert(!/PRIVATE_|body_base64|sha256=|fixture-events/.test(await view.locator('body').innerText()))
  if (name && process.env.SF_SCREENSHOTS) {
    await view.mouse.move(0, 0)
    await view.screenshot({path: process.env.SF_SCREENSHOTS + '/events-' + name + '.png', animations: 'disabled'})
  }
}

async function sync() {
  await label('Off')
  assert.equal(await page.locator('summary').filter({ hasText: 'GitHub events' }).count(), 1)
  assert(!await id.isVisible())
  await summary.click()
  await events.getByText(installation, { exact: true }).waitFor()
  await events.getByText(repository, { exact: true }).waitFor()
  assert.equal(await events.locator('input,textarea').count(), 1)
  assert.equal(await action.inputValue(), 'sync')
  assert(await action.locator('option[value=prepare]').isDisabled())
  assert(await enable.isDisabled())
  for (const bad of ['0', '01', '-1', '123.0', '123e2', '9223372036854775808']) {
    await id.fill(bad)
    assert(await enable.isDisabled())
  }
  await id.fill('42')
  const guide = await openHelp(page, events.getByRole('link', {name:'How to set up the relay'}), 'delivery.html#connect-an-existing-receiver')
  await guide.getByText('gh api --hostname github.com repos/OWNER/REPOSITORY --jq .id').waitFor()
  await guide.close()
  assert.equal(await id.inputValue(), '42')
  await enable.click()
  await alert.getByText(/numeric repository ID/).waitFor()
  await label('Off')
  assert.deepEqual(posts, [{ action: 'sync', revision, installation_id: installation, repository_id: '42' }])
  await page.reload()
  await summary.click()
  await id.fill(repoId)
  await page.route(endpoint, route => route.fulfill({ status:409, json:{error:'PRIVATE_ERROR'} }), {times:1})
  await enable.click()
  await alert.getByText(/numeric repository ID/).waitFor()
  await shot()
  await page.reload()
  await summary.click()
  await id.fill(repoId)
  await shot('sync-dark')
  await page.setViewportSize({width:320,height:710})
  await shot()
  // Commit once then lose the response. The page must reconcile without replay.
  await page.route(endpoint, async route => {
    posts.push(route.request().postDataJSON())
    assert((await route.fetch()).ok())
    await route.abort()
  }, { times: 1 })
  await enable.click()
  await alert.getByText(/Couldn’t confirm/).waitFor()
  await label('Sync only')
  await page.reload()
  await label('Sync only')
  assert.equal(posts.length, 2)
  assert.deepEqual(posts.at(-1), { action: 'sync', revision, installation_id: installation, repository_id: repoId })
  console.log('✓ Off by default, track only, numeric IDs, mismatch and lost response without replay')
}

async function prepare() {
  await label('Sync only')
  await receipt.getByText('Synced').waitFor()
  await filter.selectOption('events')
  assert.equal(await page.getByRole('article').count(), 1)
  await filter.selectOption('')
  await summary.click()
  assert.equal(await action.count(), 0)
  await disable.waitFor()
  await button('Change mode · Track only', calc).click()
  await dialog.getByLabel('Maintenance mode').selectOption('prepare')
  await dialog.getByText(/turns off GitHub events/).waitFor()
  await button('Save mode', dialog).click()
  await label('Off')
  await summary.click()
  await id.fill(repoId)
  await action.selectOption('prepare')
  // An owner changing the shared lead in another window must invalidate the draft.
  const path = origin + '/api/maintenance'
  const board = await (await page.request.get(path)).json()
  const response = await page.request.post(path, {data: { revision: board.revision, lead: {...board.lead, effort:'medium'} }})
  assert(response.ok())
  const current = (await response.json()).projects.find(p => p.id === project)
  await id.waitFor({state:'hidden'})
  await summary.click()
  assert.equal(await action.inputValue(), 'sync')
  assert.equal(await id.inputValue(), '')
  await id.fill(repoId)
  await action.selectOption('prepare')
  await events.getByText(/Up to one automatic start per project per UTC day/).waitFor()
  await events.getByText(/Model fees may apply/).waitFor()
  await events.getByText(/Codex · maintenance · medium effort/).waitFor()
  await events.getByText(/PR events only sync/).waitFor()
  await shot('enable-dark')
  await page.setViewportSize(phone)
  await summary.evaluate(el => el.scrollIntoView({block:'start'}))
  await shot('enable-phone-dark')
  await enable.click()
  await label('Reviewed fixes')
  await summary.getByText(/Automatic starts today .*0 of 1/).waitFor()
  assert.deepEqual(posts, [{action:'prepare', revision:current.events.revision, installation_id:installation, repository_id:repoId}])
  await button('Change lead').click()
  await dialog.getByText(/turns off GitHub events across projects/).waitFor()
  await button('Cancel', dialog).click()
  console.log('✓ Synced receipt, project filter, mode reset, stale draft cleared and bounded opt-in')
}

async function review() {
  await label('Reviewed fixes')
  await summary.getByText(/Automatic starts today .*1 of 1/).waitFor()
  await receipt.getByText('Queued').waitFor()
  await calc.getByText('Ready for integration').waitFor()
  const link = await receipt.getByRole('link', {
    name: 'Open review · Mini-sprint #1 · Dependabot alert #17 · dep-17 (npm)', exact: true,
  }).getAttribute('href')
  assert.equal(link, '?review=' + run)
  assert.equal(await receipt.getByRole('link', {name:'Alert #17 · dep-17 (npm)', exact:true}).getAttribute('href'),
    'https://github.com/' + repository + '/security/dependabot/17')
  assert(await receipt.locator('time').getAttribute('datetime'))
  await shot('review-dark')
  await receipt.getByRole('link', {name:'Open review'}).click()
  await button('Git handoff').waitFor()
  assert.equal(await page.getByLabel('Select run').inputValue(), run)
  for (const login of [owner, member]) {
    const remote = await collaborator(browser, repo, login)
    remote.on('pageerror', e => issues.push(e.name))
    remote.on('request', r => {
      if (/\/api\/maintenance|\/maintenance\/events|\/assets\/Maintenance-/.test(r.url())) issues.push('Remote settings')
    })
    try {
      const host = 'https://subfloor.example.ts.net'
      await remote.goto(host + '/' + link)
      if (login === member) {
        await remote.getByText(/review or output is unavailable/).waitFor()
        assert.equal(await remote.getByLabel('Select run').count(), 0)
        assert.equal(await button('Maintenance', remote).count(), 0)
        continue
      }
      await remote.getByRole('heading', {name:'Build review'}).waitFor()
      await remote.getByText('Review approved', {exact:true}).first().waitFor()
      assert.equal(await remote.getByLabel('Select run').inputValue(), run)
      const current = new URL(remote.url()).searchParams
      assert.equal(current.get('project'), project)
      assert.equal(current.get('conversation'), conversation)
      await shot('review-phone-dark', remote)
      await remote.goto(host + admin)
      await button('Environments', remote).waitFor()
      assert.equal(await button('Maintenance', remote).count(), 0)
    } finally { await remote.close() }
  }
  assert.equal(posts.length, 0)
  console.log('✓ Exact local and paired phone review, no member access or remote maintenance controls')
}

async function held() {
  await page.locator('[data-theme=Light]').first().waitFor()
  await label('Reviewed fixes')
  await summary.getByText(/Automatic starts today .*1 of 1/).waitFor()
  await receipt.getByText('Held').waitFor()
  await receipt.getByText(/already used/).waitFor()
  await receipt.getByRole('link', { name:'Alert #18' }).waitFor()
  assert.equal(await receipt.getByRole('link', { name:'Open review' }).count(), 0)
  assert(await button('Prepare fix', calc).isEnabled())
  await summary.click()
  await disable.waitFor()
  await shot('held-light')
  await page.setViewportSize(phone)
  await calc.evaluate(el => el.scrollIntoView({block:'start'}))
  await shot('held-phone-light')
  assert.equal(posts.length, 0)
  console.log('✓ Daily limit held reason with source link, explicit manual action remains available')
}

async function paused() {
  await page.setViewportSize(phone)
  await label('Paused')
  await summary.click()
  await events.getByText(/signed GitHub relay/).waitFor()
  const guide = await openHelp(page, events.getByRole('link', {name:'How to set up the relay'}), 'delivery.html#connect-an-existing-receiver')
  await guide.locator('main :target + ol').getByText(/0600/).first().waitFor()
  await guide.close()
  await calc.evaluate(el => el.scrollIntoView({block:'start'}))
  await shot('paused-phone-light')
  await disable.click()
  await label('Off')
  await summary.click()
  assert.equal(await events.locator('input,select,textarea,button').count(), 0)
  assert.deepEqual(posts, [{ action:'off', revision }])
  await page.setViewportSize({width:320,height:710})
  await shot()
  console.log('✓ Missing profile, opt-out without a profile or GitHub read')
}

try {
  await page.goto(origin + admin)
  if (phase === 'sync') await sync()
  else if (phase === 'enable') await prepare()
  else if (phase === 'review') await review()
  else if (phase === 'held') await held()
  else if (phase === 'paused') await paused()
  else assert.fail()
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
