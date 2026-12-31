// Run only via integration.py --acceptance-ui, with disposable Git and GitHub fixtures.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { collaborator } from './sharing.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, payload] = process.argv.slice(2)
const { project, run, commit, base, tree, repo, owner, member, head } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu',
  '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'] })
const desktop = { width: 1366, height: 900 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop, serviceWorkers: 'block' })
page.setDefaultTimeout(10000)
const issues = []
page.on('pageerror', e => issues.push(e.message))
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const dialog = page.getByRole('dialog', { name: 'Git handoff' })
const latest = dialog.getByRole('region', { name: 'Check after the merge' })
async function shot(name, view = page) {
  await view.evaluate(() => document.fonts.ready)
  const overflow = await view.locator('body, main, dialog, dialog .body, dialog .block, dialog pre, .review')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  assert.doesNotMatch(await view.locator('body').innerText(), /PRIVATE_/)
  if (name && process.env.SF_SCREENSHOTS) {
    await view.mouse.move(0, 0)
    await view.screenshot({path: process.env.SF_SCREENSHOTS + '/integration-' + name + '.png', animations: 'disabled'})
  }
}
async function open() {
  await page.goto(origin + '/?project=' + project + '&review=' + run)
  await button('Git handoff').click()
  await dialog.getByRole('link', {name:'Download bundle'}).waitFor()
  assert.equal(await dialog.locator('input, textarea, select').count(), 0)
}
const phases = {
  async none() {
    await open()
    assert.equal(await latest.count(), 0)
    assert.equal(await dialog.getByRole('alert').count(), 0)
  },
  async running() {
    await open()
    await latest.getByText('Checking on dev').waitFor()
    await shot('running')
    await button('Cancel check', latest).click()
    await latest.getByText('Check cancelled').waitFor()
    console.log('✓ A running check shows in Git handoff and can be cancelled there')
  },
  async failed() {
    await open()
    await latest.getByText('Check failed', {exact:true}).waitFor()
    await latest.getByText(/Earlier checks · 1/).waitFor()
    await shot('failed')
  },
  async passed() {
    await open()
    await latest.getByText('Dev check passed', {exact:true}).waitFor()
    for (const hash of [commit, base, tree, head]) await latest.getByText(hash, {exact:true}).waitFor()
    assert.equal(await latest.getByText('success', {exact:true}).count(), 2)
    await latest.getByText('Operator record · Released externally').waitFor()
    assert.match(await latest.getByRole('link', {name:/answer.gif/}).getAttribute('href'), /^\/api\/outputs\/[0-9a-f-]{36}$/)
    await shot('passed')
    await page.setViewportSize(phone)
    await latest.evaluate(el => el.scrollIntoView({block:'start'}))
    await shot('passed-phone')
    await page.setViewportSize({width:320,height:710})
    await latest.getByText(/Earlier checks/).click()
    await latest.locator('.earlier summary').first().click()
    await latest.getByText(/Verification log · Failed/).waitFor()
    await shot()
    for (const login of [member, owner]) {
      const remote = await collaborator(browser, repo, login)
      try {
        await remote.goto('https://subfloor.example.ts.net/?review=' + run)
        if (login === member) {
          await remote.getByText(/review or output is unavailable/).waitFor()
          continue
        }
        await button('Git handoff', remote).click()
        await remote.getByText('Dev check passed', {exact:true}).waitFor()
      } finally { await remote.close() }
    }
    console.log('✓ Passed check with merged PR, CI, Live drive proof, an earlier record and its history, only for its owner')
  },
  async stale() {
    await open()
    await latest.getByText(/Historical · Dev check passed/).waitFor()
    await latest.getByText(/dev target or saved checks changed/).waitFor()
  },
}
try {
  await phases[phase]()
  assert.deepEqual(issues, [])
} catch (error) {
  console.error(phase, issues, (await page.locator('body').innerText()).slice(-1800))
  throw error
} finally {
  await browser.close()
}
