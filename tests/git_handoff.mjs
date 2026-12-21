// Driven by integration.py --git-handoff-ui against a disposable loopback host.
import { strict as assert } from 'node:assert'
import { existsSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { openHelp, helpUrl, serveDocs, githubMarkdown } from './help.mjs'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, home, quick, later, stalled, run, tree, parent } = JSON.parse(payload)
const url = 'http://127.0.0.1:' + port
const projectURL = url + '/?project=' + project
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const desktop = { width: 1366, height: 900 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop })
page.setDefaultTimeout(7500)
const issues = []
const requests = []
page.on('pageerror', e => issues.push(e.message))
page.on('request', req => requests.push(req.url()))
const patch = page.getByRole('link', { name: 'Download patch', exact: true })
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const open = button('Git handoff')
const dialog = page.getByRole('dialog', { name: 'Git handoff' })
const bundle = dialog.getByRole('link', { name: 'Download bundle' })
const shot = async name => {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png' })
}
async function fits() {
  await page.evaluate(() => document.fonts.ready)
  const overflow = await page.locator('body, main, dialog, dialog .body, dialog pre, .review, .transfer')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
}
async function review(id) {
  await page.goto(projectURL + '&review=' + id)
  await patch.waitFor()
  assert.equal(await patch.getAttribute('href'), '/api/runs/' + id + '/patch')
}
async function guideLoading() {
  assert(!requests.some(r => /assets\/(tailscale|Integration)-|\/acceptance$|\/(help|guide)\//.test(r)))
  await page.goto(projectURL + '&draft=DEV')
  const draft = page.getByLabel('Message', { exact: true })
  await draft.fill('Keep this private draft')
  await button('Settings').click()
  await button('Connections').click()
  const link = page.getByRole('link', { name: 'Device tagging guide' })
  const target = 'tailscale.html#1-set-up-access-in-tailscale'
  assert.equal(await link.getAttribute('href'), helpUrl(target))
  const before = await page.evaluate(() => performance.timeOrigin)
  const context = page.context()
  const popup = () => context.waitForEvent('page', { timeout: 7500 })

  // The hosted Markdown request can be delayed, while the self-hosted reader
  // can be closed while its stylesheet is still in flight.
  await serveDocs(context)
  const resource = helpUrl(githubMarkdown ? 'tailscale.html' : 'style.css')
  let resume
  const pause = new Promise(resolve => { resume = resolve })
  await context.route(resource, async route => { await pause; await route.fallback() }, { times: 1 })
  const pending = popup()
  const requested = context.waitForEvent('request', { predicate: req => req.url() === resource, timeout: 7500 })
  await link.click()
  await requested
  if (githubMarkdown) {
    assert.equal(await page.evaluate(() => performance.timeOrigin), before)
    resume()
    await (await pending).close()
  } else {
    await (await pending).close()
    resume()
  }
  await context.route(helpUrl('tailscale.html'), route => route.fulfill({
    status: 503, contentType: 'text/plain', body: 'Unavailable',
  }), { times: 1 })
  const [failed] = await Promise.all([popup(), link.click()])
  await failed.getByText('Unavailable').waitFor()
  await failed.close()
  const retry = await openHelp(page, link, target)
  await retry.close()
  assert.equal(await page.evaluate(() => performance.timeOrigin), before)
  await button('Chats').click()
  assert.equal(await draft.inputValue(), 'Keep this private draft')

  const bookmark = await browser.newPage()
  const api = []
  bookmark.on('request', req => { if (req.url().includes('/api/')) api.push(req.url()) })
  await bookmark.context().route(/^https?:\/\/(?!127\.0\.0\.1:)/, route => route.abort())
  await serveDocs(bookmark.context())
  await bookmark.goto(projectURL + '&guide=tailscale')
  await bookmark.waitForURL(helpUrl(target))
  await bookmark.locator('main :target').waitFor()
  assert.deepEqual(api, [])
  await bookmark.close()
  console.log('✓ Device guide tolerates delayed requests, retries after an outage, preserves the draft and opens from an old bookmark.')
}

try {
  for (const id of [later, stalled]) {
    await review(id)
    assert.equal(await open.count(), 0)
  }
  assert(!requests.some(r => /assets\/(GitHandoff|tailscale)-/.test(r)))
  await review(quick)
  await open.click()
  await dialog.getByText(/excludes later worktree edits/).waitFor()
  assert.equal(await bundle.getAttribute('href'), '/api/runs/' + quick + '/bundle')
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'hidden' })
  await page.getByLabel('Select run').selectOption(later)
  await page.locator('a[href="/api/runs/' + later + '/patch"]').waitFor()
  assert.equal(await open.count(), 0)
  console.log('✓ A historical reviewed build keeps its original handoff. Ordinary and stalled runs offer only the patch.')

  await review(run)
  await fits()
  await shot('git-review')
  await open.click()
  await dialog.getByText('Round 2 · Approved').waitFor()
  await dialog.getByText(tree, { exact: true }).waitFor()
  await dialog.getByText(parent, { exact: true }).waitFor()
  assert.equal(await bundle.getAttribute('href'), '/api/runs/' + run + '/bundle')
  assert(await bundle.evaluate(el => el.hasAttribute('download')))
  assert(!requests.some(r => r.endsWith('/bundle')))
  await fits()
  await shot('git-handoff')
  const [file] = await Promise.all([page.waitForEvent('download'), bundle.click()])
  assert.equal(file.url(), url + '/api/runs/' + run + '/bundle')
  assert.equal(file.suggestedFilename(), 'subfloor-' + run + '.bundle')
  await file.saveAs(home + '/Downloads/' + file.suggestedFilename())
  await page.evaluate(() => {
    window.copied = []
    Object.defineProperty(navigator, 'clipboard', { value: {
      writeText: async text => {
        if (window.copied.length === 3) throw Error('Clipboard unavailable')
        window.copied.push(text)
      }
    } })
  })
  for (const label of ['import', 'comparison']) await button('Copy ' + label + ' commands').click()
  const commands = await page.evaluate(() => window.copied)
  assert.deepEqual(commands, await dialog.locator('pre:visible code').allTextContents())
  writeFileSync(home + '/commands.json', JSON.stringify(commands))
  const retryCommand = 'scripts/subfloor cli bundle ' + run + ' --output ' + file.suggestedFilename()
  await button('Copy server download command', dialog).click()
  assert.equal(await page.evaluate(() => window.copied[2]), retryCommand)
  await button('Copy import commands').click()
  await dialog.getByText('Select and copy the commands manually.').waitFor()
  await button('Copy server download command', dialog).click()
  await dialog.getByText(retryCommand, { exact: true }).waitFor()
  await button('Close', dialog).click()
  await page.setViewportSize(phone)
  await fits()
  await shot('phone-git-review')
  await open.click()
  await bundle.waitFor()
  await fits()
  await shot('phone-git-handoff')
  await page.setViewportSize({ width: 320, height: 740 })
  await fits()
  const guide = await openHelp(page, dialog.getByRole('link', {name:'Docs'}), 'delivery.html#take-an-approved-result-into-git')
  await guide.getByText(/git bundle verify/).first().waitFor()
  await guide.getByText(/cli bundle RUN_ID --output NEW_FILENAME/).waitFor()
  await guide.close()
  await bundle.waitFor()
  await fits()
  assert((await page.request.post(url + '/api/preferences', { data: { theme: 'Light' } })).ok())
  await review(run)
  await page.locator('[data-theme=Light]').first().waitFor()
  await page.setViewportSize(phone)
  await open.click()
  await bundle.waitFor()
  await fits()
  await shot('phone-git-handoff-light')
  await page.setViewportSize(desktop)
  await fits()
  await shot('git-handoff-light')
  console.log('✓ Final approved round, direct download, import and comparison commands, clipboard fallback, desktop and phone.')
  await page.route('**/assets/GitHandoff-*.js', route => route.abort())
  await review(run)
  await open.click()
  await dialog.getByRole('alert').waitFor()
  await button('Close', dialog).click()
  await patch.waitFor()
  await guideLoading()
  assert.deepEqual(issues, [])
} catch (error) {
  console.error(page.url(), issues, (await page.locator('body').innerText()).slice(-900))
  throw error
} finally {
  await browser.close()
}
