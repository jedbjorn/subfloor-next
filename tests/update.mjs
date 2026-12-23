// Run only through integration.py --update, against its disposable release install.
// fresh: no project yet, the drawer leads to Global settings → Server and its newer version;
// available: the same from a project; update: click Update, follow the restart and see the result once.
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
  // The hidden words an element's aria-describedby points at.
  const described = async locator => {
    const ids = (await locator.getAttribute('aria-describedby') ?? '').split(' ').filter(Boolean)
    return (await Promise.all(ids.map(id => page.locator('#' + id).textContent()))).join(' ')
  }
  // The amber notice leads from the drawer to Global settings → Server, with or without a project.
  async function follow(name) {
    await page.locator('#workspace-home').click()
    const entry = page.getByRole('dialog', { name: 'Navigation' }).getByRole('button', { name: 'Global settings' })
    await entry.waitFor()
    // Marked (other Global settings items may outrank the amber notice).
    assert.match(await described(entry), /^Needs attention/)
    if (name) await shot(page, name + '-drawer')
    await entry.click()
    const tab = page.getByRole('group', { name: 'Global settings sections' }).getByRole('button', { name: /^Server/ })
    await tab.waitFor()
    assert.equal(await described(tab), 'Update available')
    if (name) await shot(page, name + '-tabs')
    await tab.click()
    return tab
  }
  if (phase === 'fresh') {
    await page.goto(local + '/')
    await page.getByRole('heading', { name: 'Add your first project' }).waitFor()
    const tab = await follow('no-project')
    await card().getByText(`Version ${version} is available.`).waitFor()
    await card().getByRole('button', { name: 'Update', exact: true }).waitFor()
    await shot(page, 'no-project')
    // Seen once: the notice goes away.
    await page.waitForFunction(t => !t.getAttribute('aria-describedby'), await tab.elementHandle(), { timeout: 30_000 })
    console.log('✓ With no project, the drawer leads to Global settings → Server and its newer version')
  } else if (phase === 'available') {
    // Project admin's Server tab is about machines; the version is not there.
    await page.goto(admin('Environments'))
    const sections = page.getByRole('group', { name: 'Project admin sections' })
    await sections.getByRole('button', { name: /^Server/ }).waitFor()
    assert.equal(await sections.getByRole('img', { name: 'Update available' }).count(), 0)
    const tab = await follow()
    await card().getByText(`Version ${version} is available.`).waitFor()
    await card().getByText('Updating restarts the server. Running work must finish first, or choose Update when idle.').waitFor()
    await card().getByRole('button', { name: 'Update', exact: true }).waitFor()
    await card().getByRole('button', { name: 'Update when idle' }).waitFor()
    await card().getByRole('button', { name: 'Check now' }).waitFor()
    await shot(card(), 'available')
    // Seen once: the notice goes away and stays away for this version.
    await page.waitForFunction(t => !t.getAttribute('aria-describedby'), await tab.elementHandle(), { timeout: 30_000 })
    console.log('✓ From a project, the drawer leads to Global settings → Server once; the card names the newer version')
  } else {
    // The address keeps Global settings → Server, so the reload after the update lands here again.
    await page.goto(local + '/?global=server')
    await card().getByText(`Version ${version} is available.`).waitFor()
    await card().getByRole('button', { name: 'Update', exact: true }).click()
    await card().getByText(/Preparing the update|Restarting the server/).waitFor()
    await shot(card(), 'updating')
    // This restart is slow (the test's migration waits): the page says it still works.
    await card().getByText('Still restarting. A busy server takes longer. This page reconnects by itself.').waitFor({ timeout: 120_000 })
    if (process.env.SF_SCREENSHOTS) {
      // No server answers now, so the look is set on the page itself.
      for (const look of ['Light', 'Dark']) {
        await page.evaluate(t => { document.documentElement.dataset.theme = t }, look)
        await page.setViewportSize({ width: 1280, height: 900 })
        await shot(card(), 'slow-' + look.toLowerCase())
        await page.setViewportSize({ width: 390, height: 844 })
        await shot(page, 'slow-phone-' + look.toLowerCase())
      }
      await page.setViewportSize({ width: 1280, height: 900 })
    }
    // The server stops and the next one starts; the page reconnects, loads the new assets
    // and shows the outcome once.
    await card().getByText(`Updated to ${version}.`).waitFor({ timeout: 300_000 })
    await card().getByText(`Subfloor Next ${version}`).waitFor()
    await shot(card(), 'updated')
    assert.equal(await card().getByRole('button', { name: 'Update', exact: true }).count(), 0)
    // The page marks the result as seen right after showing it. Closed before that
    // lands, it would show once more; wait, so the next check reads it marked.
    // (waitForFunction takes the promise itself for a yes, so ask from here.)
    for (let i = 0; await page.evaluate(async () => (await (await fetch('/api/server-update')).json()).outcome) !== null; i++) {
      assert.ok(i < 120, 'The outcome was never marked as seen')
      await page.waitForTimeout(500)
    }
    console.log('✓ Update from the page follows the restart and shows the result')
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
