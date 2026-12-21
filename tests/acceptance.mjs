// Run only via integration.py --acceptance-ui, with disposable Git, GitHub and ntfy fixtures.
import { strict as assert } from 'node:assert'
import { existsSync, readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join, dirname } from 'node:path'
import { collaborator } from './sharing.mjs'
import { openHelp } from './help.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, payload] = process.argv.slice(2)
const { project, run, commit, base, tree, repo, owner, member, verify, click, head, blocked } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const review = origin + '/?project=' + project + '&review=' + run
const api = origin + '/api/runs/' + run + '/acceptance'
const log = join(dirname(repo), 'github.log')
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu',
  '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'] })
const desktop = { width: 1366, height: 900 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop, serviceWorkers: 'block' })
page.setDefaultTimeout(10000)
const issues = []
const posts = []
page.on('pageerror', e => issues.push(e.message))
await page.route('**/*', route => {
  const request = route.request()
  const url = new URL(request.url())
  if (url.origin !== origin || /\/(connections|models\/refresh)$/.test(url.pathname)) {
    issues.push('Unexpected request')
    return route.abort()
  }
  if (request.method() === 'POST' && request.url().startsWith(api)) posts.push(request.postDataJSON())
  return route.continue()
})
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const dialog = page.getByRole('dialog', { name: 'Git handoff' })
const latest = dialog.getByRole('region', { name: 'Latest check' })
const check = button('Check integration on dev', dialog)
const refresh = button('Refresh', dialog)
const record = dialog.getByLabel('Operator record')
const confirm = button('Confirm record', dialog)
const pr = dialog.getByLabel('Merged PR number')
const ready = latest.getByText('Dev check passed', {exact:true})
async function shot(name, view = page) {
  await view.evaluate(() => document.fonts.ready)
  const overflow = await view.locator('body, main, dialog, dialog .body, dialog .segments, dialog .block, dialog pre, .review')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  assert.doesNotMatch(await view.locator('body').innerText(), /PRIVATE_|SF_NTFY_CONFIG/)
  if (name && process.env.SF_SCREENSHOTS) {
    await view.mouse.move(0, 0)
    await view.screenshot({path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled'})
  }
}
async function open() {
  await page.goto(review)
  await button('Git handoff').click()
  assert.equal(await dialog.getByRole('link', {name:'Download bundle'}).getAttribute('href'), '/api/runs/' + run + '/bundle')
  await button('Integration', dialog).click()
  await dialog.getByText(tree, {exact:true}).first().waitFor()
  assert.equal(posts.length, 0)
}
async function start(number = null) {
  if (number) await pr.fill(String(number))
  const result = page.waitForResponse(r => r.url() === api && r.request().method() === 'POST')
  await check.click()
  const response = await result
  assert(response.ok(), await response.text())
  const request = posts.at(-1)
  assert.deepEqual(Object.keys(request).sort(), ['commit', 'number', 'request_id', 'revision'])
  assert.match(request.request_id, /^[0-9a-f-]{36}$/)
  assert.equal(request.commit, commit)
  assert.equal(request.number, number)
}
async function mark(value, label) {
  await record.selectOption(value)
  if (phase === 'maintenance') await dialog.getByText(/confirming sends a deployment reminder/).waitFor()
  await confirm.click()
  await latest.getByText('Operator record · ' + label, {exact:false}).waitFor()
  assert.equal(posts.at(-1).decision, value)
  assert.equal(posts.at(-1).commit, commit)
  assert(await confirm.isDisabled())
}
async function maintenance() {
  await open()
  assert.equal(await pr.inputValue(), '')
  await start()
  await ready.waitFor()
  await latest.getByText(/Local Git only/).waitFor()
  assert.equal(posts.length, 1)
  await record.selectOption('needed')
  await shot('maintenance-decision-dark')
  await mark('needed', 'Needs my deployment')
  assert.equal(posts.length, 2)
  await shot('maintenance-record-dark')
  console.log('✓ Local confirmation and explicit operator decision after the maintenance fix passed')
}
async function tap() {
  await page.goto(origin + '/?project=' + project + '&tab=admin&admin=Maintenance')
  const summary = page.getByRole('article', {name:'Calculator'}).locator('summary').filter({hasText:'Private ntfy alerts'})
  await summary.getByText(/Last attempt · Needs my deployment/).waitFor()
  await summary.getByText('Accepted by ntfy').waitFor()
  await shot('maintenance-sent-dark')
  assert.equal(click, 'https://subfloor.example.ts.net/?review=' + run + '&integration=1')
  for (const login of [member, owner]) {
    const remote = await collaborator(browser, repo, login)
    remote.on('pageerror', e => issues.push(e.message))
    const queries = []
    remote.on('request', r => {
      queries.push(r.url())
      if (r.method() !== 'GET') issues.push('Unexpected write from the link')
    })
    try {
      if (login === owner) {
        await remote.goto(click.replace(run, blocked))
        await remote.getByLabel('Select run').waitFor()
        assert.equal(await remote.getByRole('dialog').count(), 0)
        await remote.goto(click.split('&')[0])
        await button('Git handoff', remote).waitFor()
        assert.equal(await remote.getByRole('dialog').count(), 0)
        assert(!queries.some(url => url.includes('/acceptance')))
      }
      await remote.goto(click)
      if (login === member) {
        await remote.getByText(/review or output is unavailable/).waitFor()
        assert(!queries.some(url => url.includes('/acceptance')))
        continue
      }
      await remote.getByText(/Operator record · Needs my deployment/).waitFor()
      assert.equal(await remote.getByLabel('Select run').inputValue(), run)
      assert.equal(await button('Integration', remote).getAttribute('aria-pressed'), 'true')
      await remote.getByRole('dialog').getByText(commit, {exact:true}).waitFor()
      assert(!queries.some(url => url.includes('/maintenance')))
      await shot('maintenance-tap-phone-dark', remote)
      await remote.goBack()
      await button('Git handoff', remote).waitFor()
      assert.equal(await remote.getByRole('dialog').count(), 0)
      await remote.goForward()
      await remote.getByText(/Operator record · Needs my deployment/).waitFor()
      await button('Close', remote).click()
      await remote.getByRole('dialog').waitFor({state:'hidden'})
      assert(!new URL(remote.url()).searchParams.has('integration'))
      assert.equal(new URL(remote.url()).searchParams.get('review'), run)
      await remote.reload()
      await button('Git handoff', remote).waitFor()
      assert.equal(await remote.getByRole('dialog').count(), 0)
    } finally { await remote.close() }
  }
  console.log('✓ Dashboard shows the third alert, phone tap opens the private decision for its exact commit')
}
async function local() {
  await open()
  assert.equal(await dialog.locator('input, textarea, select').count(), 0)
  await dialog.getByText('sleep 20').waitFor()
  await start()
  await latest.getByText('Checking on dev').waitFor()
  await shot('running-dark')
  await button('Cancel check').click()
  await latest.getByText('Check cancelled').waitFor()
  assert.equal(await confirm.count(), 0)

  const path = origin + '/api/projects/' + project + '/environments'
  async function configure(command, live_drive = '') {
    const target = (await (await page.request.get(path)).json()).environments.find(e => e.active)
    assert((await page.request.post(path, {data: {action:'configure', id:target.id,
      revision:target.settings_revision, verify:command, activate:true, packs:['linux'], live_drive}})).ok())
  }
  // A settings change elsewhere must never put an unseen command under the pointer.
  await button('Check again').click()
  await check.waitFor()
  await configure('exit 1')
  await dialog.getByText(/Refresh to confirm the new details/).waitFor()
  assert(await check.isDisabled())
  await refresh.click()
  await dialog.getByText('exit 1', {exact:true}).waitFor()
  await start()
  await latest.getByText('Check failed', {exact:true}).waitFor()
  assert.equal(await confirm.count(), 0)
  await shot('failed-dark')
  // A tiny fixture file exercises download and expiry through the private media route.
  const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII='
  await configure(verify, 'echo ' + png + ' | base64 -d > "$SF_PROOF_DIR/answer.png"')
  await button('Check again').click()
  await dialog.getByText(verify, {exact:true}).waitFor()
  await dialog.getByText(/Add-ons · linux/).first().waitFor()
  await dialog.getByText('Live drive', {exact:true}).waitFor()
  for (const hash of [commit, base, tree]) await dialog.getByText(hash, {exact:true}).first().waitFor()
  await shot('local-preview-dark')
  await page.setViewportSize(phone)
  await shot('local-preview-phone-dark')
  await start()
  await ready.waitFor()
  const proof = latest.getByRole('link', {name:/answer.png/})
  const url = await proof.getAttribute('href')
  assert.match(url, /^\/api\/outputs\/[0-9a-f-]{36}$/)
  const [file] = await Promise.all([page.waitForEvent('download'), proof.click()])
  assert.equal(file.url(), origin + url)
  assert.equal(readFileSync(await file.path()).toString('base64'), png)
  await shot('evidence-phone-dark')
  await page.setViewportSize(desktop)
  // Losing the response after commit requires a read, not another decision.
  const before = posts.length
  await page.route(api + '/decision', async route => {
    posts.push(route.request().postDataJSON())
    assert((await route.fetch()).ok())
    await route.abort()
  }, {times:1})
  await record.selectOption('none')
  await confirm.click()
  await dialog.getByRole('alert').waitFor()
  assert.equal(await ready.count(), 0)
  await refresh.click()
  await latest.getByText('Operator record · No deployment needed').waitFor()
  assert.equal(posts.length, before + 1)
  await mark('released', 'Released externally')
  await latest.getByText('Previous decisions').waitFor()
  await shot('history-dark')
  const count = posts.length
  await page.route(api, route => route.abort(), {times:1})
  await refresh.click()
  await dialog.getByRole('alert').waitFor()
  assert.equal(await ready.count(), 0)
  assert.equal(await record.count(), 0)
  await refresh.click()
  await ready.waitFor()
  await page.route(api + '/decision', route => route.fulfill({status:409, json:{error:'PRIVATE_ERROR'}}), {times:1})
  await record.selectOption('needed')
  await confirm.click()
  await dialog.getByRole('alert').waitFor()
  assert.equal(await ready.count(), 0)
  await shot('conflict-dark')
  await refresh.click()
  await ready.waitFor()
  assert.equal(posts.length, count)
  await page.setViewportSize({width:320,height:710})
  await dialog.getByText(/Earlier checks/).click()
  await dialog.locator('.earlier summary').first().click()
  await dialog.getByText(/Verification log · Failed/).waitFor()
  await shot()
  console.log('✓ Concluded sprint, cancellation, failure, private Live drive file, decisions, interruption and stale request')
}
async function github() {
  const calls = readFileSync(log, 'utf8')
  await open()
  await latest.getByText(phase === 'success' ? /Check blocked/ : /Historical/).waitFor()
  assert.equal(await record.count(), 0)
  if (phase === 'moved') {
    await latest.getByText(/checkout no longer confirms/).waitFor()
    await shot('checkout-moved-light')
    await button('Local branch').click()
    await dialog.getByRole('link', {name:'Download bundle'}).waitFor()
    assert.equal(readFileSync(log, 'utf8'), calls)
    console.log('✓ New checkout with identical tree voids the current pass and preserves the export')
    return
  }
  if (phase === 'advisory') await latest.getByText(/answer.png · Expired/).waitFor()
  await button('Check again').click()
  await pr.waitFor()
  assert.equal(await pr.inputValue(), '')
  assert.equal(await check.isDisabled(), phase !== 'advisory')
  if (phase === 'advisory') {
    await start()
    await ready.waitFor()
    await latest.getByText(/Local Git only/).waitFor()
    await button('Check again').click()
    await pr.waitFor()
  }
  for (const bad of ['0', '1e2', '4.20', '2147483648']) {
    await pr.fill(bad)
    assert(await check.isDisabled())
  }
  await pr.fill('42')
  await dialog.getByText(/before and after the dev run/).waitFor()
  assert.equal(readFileSync(log, 'utf8'), calls)
  if (phase === 'required') {
    await dialog.getByText(/Check · App 15368/).first().waitFor()
    const guide = await openHelp(page, dialog.getByRole('link', {name:'Docs'}), 'delivery.html#verify-the-integrated-commit-on-dev')
    await guide.close()
    assert.equal(await pr.inputValue(), '42')
    await shot('required-preview-light')
    await page.setViewportSize(phone)
    await shot('required-preview-phone-light')
  }
  await start(42)
  if (phase === 'required') {
    await latest.getByText('Check blocked').waitFor()
    await latest.getByText('failure', {exact:true}).waitFor()
    assert.equal(await record.count(), 0)
    await shot('required-failed-phone-light')
  } else {
    await ready.waitFor()
    await latest.getByText(head, {exact:true}).waitFor()
    if (phase === 'advisory') await latest.getByText('failure', {exact:true}).waitFor()
    else assert.equal(await latest.getByText('success', {exact:true}).count(), 2)
    await shot(phase + '-light')
    await page.setViewportSize(phone)
    await shot(phase + '-phone-light')
    await page.setViewportSize({width:320,height:710})
    await shot()
  }
  console.log('✓ Merged PR checks · ' + phase)
}
try {
  if (phase === 'before') {
    await open()
    await dialog.getByText(/Server HEAD is still the reviewed base/).waitFor()
    assert(await check.isDisabled())
    assert.equal(await record.count(), 0)
    await shot('before-dark')
    await page.setViewportSize(phone)
    await shot('before-phone-dark')
  } else if (phase === 'maintenance') await maintenance()
  else if (phase === 'tap') await tap()
  else if (phase === 'local') await local()
  else {
    if (phase === 'advisory') assert((await page.request.post(origin + '/api/preferences', {data:{theme:'Light'}})).ok())
    await github()
  }
  assert.deepEqual(issues, [])
} catch (error) {
  console.error(phase, issues, (await page.locator('body').innerText()).slice(-1800))
  throw error
} finally {
  await browser.close()
}
