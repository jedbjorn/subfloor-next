// Driven by integration.py --github-boundary: a refusal in Git handoff and Check in.
import { strict as assert } from 'node:assert'
import { existsSync, mkdirSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, run, phase } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const page = await browser.newPage({ viewport: { width: 1366, height: 900 } })
page.setDefaultTimeout(7500)
const issues = []
page.on('pageerror', e => issues.push(e.message))
await page.route('**/*', route => {
  if (new URL(route.request().url()).origin === origin) return route.continue()
  issues.push(route.request().url())
  return route.abort()
})
const dialog = page.getByRole('dialog', { name: 'Git handoff' })
const checkin = page.getByRole('dialog', { name: 'Check in' })
const shots = process.env.SF_SCREENSHOTS
const theme = value => page.evaluate(t => { document.documentElement.dataset.theme = t }, value)
async function shot(name) {
  for (const [scheme, width, height] of [['light', 1366, 900], ['dark', 1366, 900], ['light', 390, 844], ['dark', 390, 844]]) {
    await theme(scheme === 'light' ? 'Light' : 'Dark')
    await page.setViewportSize({ width, height })
    const overflow = await page.locator('body, dialog, dialog .body, .pull, .item')
      .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
    assert.deepEqual(overflow, [])
    if (!shots) continue
    mkdirSync(shots, { recursive: true })
    await page.waitForTimeout(250)
    await page.screenshot({ path: `${shots}/${name}-${scheme}${width < 400 ? '-phone' : ''}.png` })
  }
  await page.setViewportSize({ width: 1366, height: 900 })
}
async function handoff() {
  await page.goto(origin + '/?project=' + project + '&review=' + run)
  await page.getByRole('button', { name: 'Git handoff', exact: true }).click()
}
async function openCheckIn() {
  await page.goto(origin + '/?project=' + project)
  await page.getByRole('button', { name: /^Check in/ }).first().click()
  await checkin.waitFor()
}
try {
  if (phase === 'refused') {
    await handoff()
    await dialog.getByText('Not sent to GitHub: a secret found').waitFor()
    await dialog.getByText('tests/sample.txt:2').waitFor()
    await dialog.getByText('Looks like a real GitHub token').waitFor()
    await dialog.getByRole('button', { name: 'Ask DEV to remove' }).waitFor()
    await shot('handoff-refused')
  } else if (phase === 'allow') {
    await openCheckIn()
    const card = checkin.getByRole('article').filter({ hasText: 'Not sent to GitHub' })
    await card.getByText('tests/sample.txt:2').waitFor()
    await shot('checkin-refused')
    await card.getByRole('button', { name: 'Allow tests/sample.txt:2' }).click()
    await card.waitFor({ state: 'detached', timeout: 20000 }).catch(async e => { console.log(await card.innerText()); throw e })
  } else if (phase === 'vault') {
    await openCheckIn()
    const card = checkin.getByRole('article').filter({ hasText: 'Not sent to GitHub' })
    await card.getByText('Vault value · Late key').waitFor()
    assert.equal(await card.getByRole('button', { name: /^Allow/ }).count(), 0)
    await shot('checkin-vault')
  } else {
    await handoff()
    await dialog.getByText('Sent as one commit. Earlier unsent commits hold a secret or a private detail and stayed on this computer.').waitFor()
    await shot('handoff-squashed')
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
