// Run only through integration.py --update, against its disposable release install.
// fresh: no project yet, the drawer leads to Global settings → Server and its newer version;
// failed: how an update ended shows on a project page until it is closed (`version` is its message);
// available: the version from a project; update: click Update, follow the restart, and see the result on
// every open page until it is closed.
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
// The result as a person sees it, in both themes and on a phone.
async function looks(page, name) {
  if (!process.env.SF_SCREENSHOTS) return
  for (const look of ['Light', 'Dark']) {
    await page.evaluate(t => { document.documentElement.dataset.theme = t }, look)
    await page.setViewportSize({ width: 1280, height: 900 })
    await shot(page, name + '-' + look.toLowerCase())
    await page.setViewportSize({ width: 390, height: 844 })
    await shot(page, name + '-phone-' + look.toLowerCase())
  }
  await page.setViewportSize({ width: 1280, height: 900 })
}
async function shot(target, name) {
  if (process.env.SF_SCREENSHOTS) await target.screenshot({ path: process.env.SF_SCREENSHOTS + '/update-' + name + '.png', animations: 'disabled' })
}
try {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, reducedMotion: 'reduce' })
  const page = await context.newPage()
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
    // The open drawer asks for the notices again, and the mark comes with the answer.
    await entry.and(page.locator('[aria-describedby]')).waitFor()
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
  } else if (phase === 'failed') {
    await page.goto(local + '/?project=' + project)
    const result = page.getByRole('status', { name: 'Server update' })
    await result.getByText(version).waitFor()
    await looks(page, 'failed')
    // Loading the page or looking at the version does not count as read.
    await page.goto(local + '/?global=server')
    await card().getByText('Subfloor Next').waitFor()
    await card().getByRole('button', { name: 'Check now' }).click()
    await card().getByRole('button', { name: 'Check now' }).and(page.locator(':enabled')).waitFor()
    await page.reload()
    await result.getByText(version).waitFor()
    await result.getByRole('button', { name: 'Close' }).click()
    await result.waitFor({ state: 'detached' })
    await page.reload()
    await card().getByText('Subfloor Next').waitFor()
    assert.equal(await result.count(), 0)
    console.log('✓ How an update ended shows on every page until the owner closes it')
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
    // Two more pages of the same person, on a chat: one idle, one with an unsent message.
    const [idle, writing] = [await context.newPage(), await context.newPage()]
    const draft = writing.getByRole('textbox', { name: 'Message' })
    for (const other of [idle, writing]) {
      other.on('pageerror', e => issues.push(e.message))
      await other.goto(local + '/?project=' + project)
      await other.getByRole('textbox', { name: 'Message' }).waitFor()
      await other.evaluate(() => { window.before = true })
    }
    await draft.fill('Not sent yet')
    await page.bringToFront()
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
    // The server stops and the next one starts; each page reconnects by itself and shows the result.
    const result = p => p.getByRole('status', { name: 'Server update' })
    for (const p of [page, idle, writing]) await result(p).getByText(`Updated to ${version}.`).waitFor({ timeout: 300_000 })
    await card().getByText(`Subfloor Next ${version}`).waitFor()
    await shot(card(), 'updated')
    assert.equal(await card().getByRole('button', { name: 'Update', exact: true }).count(), 0)
    // The idle page loaded the new version. The other keeps its unsent message, and loads it once that is gone.
    assert.equal(await idle.evaluate(() => window.before), undefined)
    assert.equal(await writing.evaluate(() => window.before), true)
    assert.equal(await draft.inputValue(), 'Not sent yet')
    await looks(idle, 'result')
    // Checking again does not take the result away. Closing it does, on every page.
    await card().getByRole('button', { name: 'Check now' }).click()
    await card().getByRole('button', { name: 'Check now' }).and(page.locator(':enabled')).waitFor()
    await result(page).getByText(`Updated to ${version}.`).waitFor()
    await draft.fill('')
    await result(page).getByRole('button', { name: 'Close' }).click()
    for (const p of [page, idle, writing]) await result(p).waitFor({ state: 'detached' })
    await writing.waitForFunction(() => !window.before)
    await draft.waitFor()
    assert.equal((await (await fetch(local + '/api/server-update')).json()).outcome, null)
    console.log('✓ Update from the page follows the restart; every open page loads the new version and shows the result until it is closed')
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
