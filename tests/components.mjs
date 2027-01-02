// Run only through integration.py --components on the disposable local host.
// The pool's Windows desktop line and the Server badge in dark, light and
// on a phone.
import { strict as assert } from 'node:assert'
import { launch } from './page.mjs'

const [port, phase, json] = process.argv.slice(2)
const { project, machine } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const addons = '/?project=' + project + '&tab=admin&admin=Add-ons&target=' + machine
const server = '/?project=' + project + '&tab=admin&admin=Server'

const browser = await launch()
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
    await line.getByText('Desktop control · dos-win-mcp 0.7.0').waitFor()
    await line.getByText('· Ready').waitFor()
    assert.equal(await line.getByRole('button', { name: 'Use 0.7.0' }).count(), 0)
    await page.getByRole('group', { name: 'Project admin sections' })
      .getByRole('img', { name: 'Add-on needs a look' }).waitFor({ state: 'detached' })
    await shot(card(page), 'addons-card-' + look)
    await shot(page, 'addons-' + look)
  }
  console.log('✓ Windows add-on card shows the automatically installed pool release in dark and light')

  const fleet = await open(server)
  const machineCard = fleet.getByRole('article', { name: 'Windows dev', exact: true })
  await desktop(machineCard).getByText('Desktop control · dos-win-mcp 0.7.0').waitFor()
  await shot(machineCard, 'server-machine-light')
  await fleet.close()

  const phone = await open(addons, { width: 390, height: 844 })
  await desktop(card(phone)).getByText('· Ready').waitFor()
  await card(phone).scrollIntoViewIfNeeded()
  await shot(card(phone), 'addons-card-phone')
  await shot(phone, 'addons-phone')
  await phone.close()
  console.log('✓ Server machine line and the phone layout')

  await theme(page, 'Dark')
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
