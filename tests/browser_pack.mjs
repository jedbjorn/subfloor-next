// Run only through integration.py --browser-pack on the disposable local host.
// The Browser add-on card on Local: its Chrome for Testing line, the owner's
// first-use note and a newer release to Use, in dark, light and on a phone.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const { project, machine } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const addons = '/?project=' + project + '&tab=admin&admin=Add-ons&target=' + machine

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
async function open(path, viewport = { width: 1280, height: 860 }) {
  const page = await browser.newPage({ viewport, reducedMotion: 'reduce' })
  page.setDefaultTimeout(10_000)
  page.on('pageerror', e => issues.push(e.message))
  await page.goto(local + path)
  return page
}
async function shot(target, name) {
  if (process.env.SF_SCREENSHOTS) {
    await target.screenshot({ path: process.env.SF_SCREENSHOTS + '/browser-' + name + '.png', animations: 'disabled' })
  }
}
async function theme(page, value) {
  const res = await page.request.post(local + '/api/preferences', { data: { theme: value } })
  assert(res.ok())
  await page.reload()
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
const card = page => page.getByRole('article', { name: 'Browser testing', exact: true })
const chrome = scope => scope.getByRole('group', { name: 'Chrome for Testing' })

try {
  const page = await open(addons)
  for (const look of ['dark', 'light']) {
    if (look === 'light') await theme(page, 'Light')
    const line = chrome(card(page))
    await line.getByText('Chrome for Testing · Playwright 1.61.0').waitFor()
    await line.getByText('· Ready').waitFor()
    await line.getByText('Hashed on its first download: Playwright publishes no checksums for its browsers.').waitFor()
    await line.getByText('Newer: Playwright 1.62.0').waitFor()
    await line.getByRole('button', { name: 'Use 1.62.0' }).waitFor()
    await card(page).getByText('PLAYWRIGHT_BROWSERS_PATH', { exact: false }).waitFor()
    await shot(card(page), 'card-' + look)
    await shot(page, 'addons-' + look)
  }
  console.log('✓ Browser card: Ready line, first-use note and a newer release, dark and light')

  const phone = await open(addons, { width: 390, height: 844 })
  await chrome(card(phone)).getByText('· Ready').waitFor()
  await card(phone).scrollIntoViewIfNeeded()
  await shot(card(phone), 'card-phone')
  await phone.close()
  await theme(page, 'Dark')
  assert.deepEqual(issues, [])
  console.log('✓ Browser card on a phone')
} finally {
  await browser.close()
}
