// Run with python3 -B tests/integration.py --harness-updates-ui
import { strict as assert } from 'node:assert'
import { existsSync, writeFileSync, renameSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { collaborator } from './sharing.mjs'
import { openHelp } from './help.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, other, revision, pause, repo, users } = JSON.parse(payload)
const home = dirname(repo)
assert.equal(home, process.env.HOME)
assert(existsSync(join(home, 'stand-in')))
const mode = value => {
  const path = join(home, '.local/bin/codex-mode')
  writeFileSync(path + '.tmp', value)
  renameSync(path + '.tmp', path)
}
const origin = 'http://127.0.0.1:' + port
const url = id => '/?tab=settings&settings=connections&project=' + id
const endpoint = origin + '/api/harness-updates'
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args:['--disable-dev-shm-usage','--disable-gpu'] })
const page = await browser.newPage({ viewport: {width:1366, height:850} })
const phone = await browser.newPage({ viewport: {width:320, height:760} })
const issues = []
const posts = []
let probes = 0
for (const tab of [page, phone]) {
  tab.setDefaultTimeout(15000)
  await tab.route('**/*', route => new URL(route.request().url()).origin === origin ? route.continue() : route.abort())
  tab.on('pageerror', e => issues.push(e.message))
  tab.on('request', request => {
    if (request.url() === endpoint && request.method() === 'POST') posts.push(request.postDataJSON())
    else if (request.url().endsWith('/api/connections')) probes++
    else if (request.method() !== 'GET' || new URL(request.url()).origin !== origin) issues.push(request.url())
  })
}
const panel = tab => tab.getByRole('region', {name:'CLI updates'})
const codex = tab => panel(tab).getByRole('group', {name:'Codex CLI'})
const button = (where, name) => where.getByRole('button', {name,exact:true})
const update = tab => button(codex(tab), 'Update when idle')
const check = button(codex(page), 'Check version')
const dialog = tab => tab.getByRole('dialog', {name:'Update Codex?'})
const confirm = tab => button(dialog(tab), 'Confirm update')
const shot = async (tab, name, target = panel(tab)) => {
  await target.evaluate(el => el.scrollIntoView({block:'center'}))
  const clipped = await tab.locator('.page-body, section, .provider, dialog[open] .body').evaluateAll(nodes =>
    nodes.filter(n => n.clientWidth && n.scrollWidth > n.clientWidth + 1).map(n => n.className))
  assert.deepEqual(clipped, [], name)
  if (process.env.SF_SCREENSHOTS) await tab.screenshot({
    path:join(process.env.SF_SCREENSHOTS, name + '.png'), animations:'disabled',
  })
}
async function apply(value, result) {
  mode(value)
  await update(page).click()
  await confirm(page).click()
  await codex(page).getByText(result, {exact:true}).waitFor()
}

try {
  const initial = await (await page.request.get(endpoint)).json()
  assert.equal(initial.providers.find(p => p.provider === 'codex').revision, revision)
  for (const login of users) {
    const remote = await collaborator(browser, repo, login)
    remote.on('request', r => { if (/harness-updates|HarnessUpdates/.test(r.url())) issues.push(r.url()) })
    await remote.goto('https://subfloor.example.ts.net' + url(project))
    await remote.getByRole('region', {name:'Accounts'}).waitFor()
    assert.equal(await panel(remote).count(), 0)
    await remote.close()
  }
  await page.goto(origin + url(project))
  await phone.goto(origin + url(other))
  await codex(page).getByText('Version unknown').waitFor()
  await panel(phone).getByText(/Paused for maintenance/).waitFor()
  const claude = panel(page).getByRole('group', {name:'Claude Code CLI'})
  assert(await button(claude, 'Check version').isDisabled())
  assert(await button(claude, 'Update when idle').isDisabled())
  const guide = await openHelp(page, panel(page).getByRole('link', {name:'How CLI updates work'}), 'models.html#update-a-shared-cli')
  await guide.getByText('SF_STARTUP_HARNESS_UPDATES', {exact:true}).waitFor()
  await guide.close()
  await shot(page, 'setup')
  await shot(phone, 'phone-setup')
  await update(phone).click()
  assert.match(await dialog(phone).innerText(), /every project on this server/)
  await shot(phone, 'phone-confirm', dialog(phone))
  await phone.keyboard.press('Escape')
  await update(page).click()
  assert.deepEqual(posts, [])
  console.log('✓ Local operator only, host policy, setup guidance and explicit shared installation confirmation')

  await update(phone).click()
  await confirm(phone).click()
  await codex(phone).getByText(/Update requested/).waitFor()
  await dialog(page).getByRole('alert').waitFor()
  assert(await confirm(page).isDisabled())
  await button(dialog(page), 'Cancel').click()
  await shot(phone, 'phone-waiting')
  await button(codex(page), 'Cancel request').click()
  await codex(phone).getByText('Update cancelled').waitFor()
  assert.deepEqual(posts[0], {provider:'codex', revision, action:'update'})
  const resume = await page.request.post(origin + '/api/' + pause, {data:{revision:1, pause_revision:2, paused:false}})
  assert(resume.ok())
  await panel(page).getByText(/Paused for maintenance/).waitFor({state:'hidden'})
  console.log('✓ Two projects, stale confirmation, shared pause and cancellation')

  // Both a stale request and a lost receipt should trigger a read, never a repeated action.
  await page.route(endpoint, route => route.request().method() === 'POST'
    ? route.fulfill({status:409, json:{error:'Request changed'}}) : route.continue())
  await check.click()
  await panel(page).getByRole('alert').filter({hasText:'Request changed'}).waitFor()
  await codex(page).getByText('Update cancelled').waitFor()
  await page.unroute(endpoint)
  await page.route(endpoint, async route => {
    if (route.request().method() !== 'POST') return route.continue()
    assert((await route.fetch()).ok())
    await route.abort()
  })
  await check.click()
  await panel(page).getByText(/Couldn’t confirm the request/).waitFor()
  await codex(page).getByText('Version checked').waitFor()
  await page.unroute(endpoint)
  assert.equal(posts.length, 4)
  assert.deepEqual(posts[2], posts[3])
  assert.match(await codex(page).innerText(), /0\.178\.0/)
  await button(panel(page), 'Reload status').click()
  await panel(page).getByRole('alert').waitFor({state:'hidden'})
  console.log('✓ Conflict, explicit retry, lost receipt and observed version without replay')

  await apply('hold', 'Update running')
  assert(await update(page).isDisabled())
  assert(await check.isDisabled())
  assert.equal(await button(codex(page), 'Cancel request').count(), 0)
  await shot(page, 'running')
  mode('change')
  await codex(page).getByText('Version changed').waitFor()
  assert.match(await codex(page).innerText(), /0\.179\.0[\s\S]*0\.178\.0/)
  await codex(phone).getByText(/refresh available models/).waitFor()
  await shot(phone, 'phone-changed')
  await apply('unchanged', 'Version unchanged')
  assert.doesNotMatch(await codex(page).innerText(), /latest|up to date/i)
  await apply('fail', 'Update failed')
  assert.doesNotMatch(await panel(page).innerText(), /PRIVATE_UPDATER/)
  await shot(page, 'failure')
  await apply('incompatible', 'Update outcome unknown')
  await codex(page).getByText(/Assignments suspended/).waitFor()
  assert(await update(page).isDisabled())
  assert(await check.isEnabled())
  await shot(page, 'unknown')
  assert.equal(probes, 2)
  assert.deepEqual(posts.map(p => p.action), ['update','cancel','check','check','update','update','update','update'])
  assert.deepEqual(issues, [])
  console.log('✓ Running controls locked, changed, unchanged, failed and unverified outcomes without extra probes')
} finally {
  await browser.close()
}
