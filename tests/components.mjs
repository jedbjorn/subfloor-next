// Run only through integration.py --components on the disposable local host.
// The Windows add-on's desktop control line, the Server machine line, the
// owner's Use and the Server badge, in dark, light and on a phone.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, json] = process.argv.slice(2)
const { project, machine } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const addons = '/?project=' + project + '&tab=admin&admin=Add-ons&target=' + machine
const server = '/?project=' + project + '&tab=admin&admin=Server'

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
    await target.screenshot({ path: process.env.SF_SCREENSHOTS + '/components-' + name + '.png', animations: 'disabled' })
  }
}
async function theme(page, value) {
  const res = await page.request.post(local + '/api/preferences', { data: { theme: value } })
  assert(res.ok())
  await page.reload()
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
const card = page => page.getByRole('article', { name: 'Windows', exact: true })
const desktop = scope => scope.getByRole('group', { name: 'Desktop control' })

try {
  if (phase === 'waiting') {
    const page = await open(addons)
    for (const look of ['dark', 'light']) {
      if (look === 'light') await theme(page, 'Light')
      const line = desktop(card(page))
      await line.getByText('Desktop control · dos-win-mcp 0.6.2').waitFor()
      await line.getByText('· Update waiting').waitFor()
      await line.getByText('The update was postponed because the desktop was in use.').waitFor()
      await shot(card(page), 'addons-card-waiting-' + look)
    }
    await theme(page, 'Dark')
    assert.deepEqual(issues, [])
    console.log('✓ A postponed update shows one amber line, dark and light')
    await browser.close()
    process.exit(0)
  }
  const page = await open(addons)
  for (const look of ['dark', 'light']) {
    if (look === 'light') await theme(page, 'Light')
    const line = desktop(card(page))
    await line.getByText('Desktop control · dos-win-mcp 0.6.5').waitFor()
    await line.getByText('· Ready').waitFor()
    await line.getByText('Newer: dos-win-mcp 0.7.0').waitFor()
    await line.getByRole('button', { name: 'Use 0.7.0' }).waitFor()
    await page.getByRole('group', { name: 'Project admin sections' })
      .getByRole('img', { name: 'Add-on needs a look' }).waitFor()
    await shot(card(page), 'addons-card-' + look)
    await shot(page, 'addons-' + look)
  }
  console.log('✓ Windows add-on card: desktop control line, newer release and the Server badge, dark and light')

  const fleet = await open(server)
  const machineCard = fleet.getByRole('article', { name: 'Windows dev', exact: true })
  await desktop(machineCard).getByText('Desktop control · dos-win-mcp 0.6.5').waitFor()
  await shot(machineCard, 'server-machine-light')
  await fleet.close()

  const phone = await open(addons, { width: 390, height: 844 })
  await desktop(card(phone)).getByText('· Ready').waitFor()
  await card(phone).scrollIntoViewIfNeeded()
  await shot(card(phone), 'addons-card-phone')
  await shot(phone, 'addons-phone')
  await phone.close()
  console.log('✓ Server machine line and the phone layout')

  // The owner's Use downloads and verifies 0.7.0, then the Check installs it.
  await desktop(card(page)).getByRole('button', { name: 'Use 0.7.0' }).click()
  await desktop(card(page)).getByText('Desktop control · dos-win-mcp 0.7.0').waitFor({ timeout: 60_000 })
  await desktop(card(page)).getByText('· Ready').waitFor({ timeout: 60_000 })
  assert.equal(await desktop(card(page)).getByRole('button').count(), 0)
  await page.getByRole('group', { name: 'Project admin sections' })
    .getByRole('img', { name: 'Add-on needs a look' }).waitFor({ state: 'detached', timeout: 60_000 })
  await shot(card(page), 'addons-card-used-light')
  await theme(page, 'Dark')
  assert.deepEqual(issues, [])
  console.log('✓ Use installs 0.7.0 and the line returns to Ready')
} finally {
  await browser.close()
}
