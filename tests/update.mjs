// Run only through integration.py --update, against its disposable release install.
// available: the Server badge and the card's newer version; update: click Update,
// follow the restart and see the result once.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, project, version] = process.argv.slice(2)
const local = 'http://127.0.0.1:' + port
const admin = view => local + '/?project=' + project + '&tab=admin&admin=' + view

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
async function shot(target, name) {
  if (process.env.SF_SCREENSHOTS) await target.screenshot({ path: process.env.SF_SCREENSHOTS + '/update-' + name + '.png', animations: 'disabled' })
}
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, reducedMotion: 'reduce' })
  page.setDefaultTimeout(15000)
  page.on('pageerror', e => issues.push(e.message))
  const card = () => page.getByRole('region', { name: 'Server version' })
  if (phase === 'available') {
    // Elsewhere in Admin the Server tab carries the amber notice.
    await page.goto(admin('Environments'))
    const badge = page.getByRole('group', { name: 'Project admin sections' }).getByRole('img', { name: 'Update available' })
    await badge.waitFor()
    await page.getByRole('group', { name: 'Project admin sections' }).getByRole('button', { name: /^Server/ }).click()
    await card().getByText(`Version ${version} is available.`).waitFor()
    await card().getByText('Updating restarts the server. Running work must finish first, or choose Update when idle.').waitFor()
    await card().getByRole('button', { name: 'Update', exact: true }).waitFor()
    await card().getByRole('button', { name: 'Update when idle' }).waitFor()
    await card().getByRole('button', { name: 'Check now' }).waitFor()
    await shot(card(), 'available')
    // Seen once: the notice goes away and stays away for this version.
    await badge.waitFor({ state: 'detached', timeout: 30_000 })
    console.log('✓ The Server tab shows Update available once; the card names the newer version')
  } else {
    await page.goto(admin('Server'))
    await card().getByText(`Version ${version} is available.`).waitFor()
    await card().getByRole('button', { name: 'Update', exact: true }).click()
    await card().getByText(/Preparing the update|Restarting the server/).waitFor()
    await shot(card(), 'updating')
    // The server stops and the next one starts; the page reconnects, loads the new assets
    // and shows the outcome once.
    await card().getByText(`Updated to ${version}.`).waitFor({ timeout: 300_000 })
    await card().getByText(`Subfloor Next ${version}`).waitFor()
    await shot(card(), 'updated')
    assert.equal(await card().getByRole('button', { name: 'Update', exact: true }).count(), 0)
    console.log('✓ Update from the page follows the restart and shows the result')
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
