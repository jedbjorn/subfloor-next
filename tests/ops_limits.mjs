// Run only through integration.py --ops-limits-ui on the disposable local host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { serve } from './serve.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const { project, host, login, portFile } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const desktop = { width: 1280, height: 900 }
const phone = { width: 390, height: 844 }
const servers = []
const issues = []
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})

async function open(url) {
  const page = await browser.newPage({ viewport: desktop, reducedMotion: 'reduce' })
  page.setDefaultTimeout(10000)
  page.on('pageerror', e => issues.push(e.message))
  await page.goto(url)
  return page
}
// Every look: wide and phone width, light and dark, nothing wider than the page.
async function views(page, base, name, ready) {
  for (const [mode, size] of [['Light', desktop], ['Dark', desktop], ['Light', phone], ['Dark', phone]]) {
    await page.setViewportSize(size)
    assert((await page.request.post(base + '/api/preferences', { data: { theme: mode } })).ok())
    await page.reload()
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, mode)
    await ready()
    const wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
    assert(wide <= 0, name + ' is ' + wide + ' px too wide at ' + size.width)
    if (process.env.SF_SCREENSHOTS) {
      await page.evaluate(() => document.fonts.ready)
      await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/ops-limits-' + name + '-' + mode.toLowerCase() +
        (size === phone ? '-phone' : '') + '.png', animations: 'disabled' })
    }
  }
  await page.setViewportSize(desktop)
}

try {
  // A project's admin: DevOps for this project, without the server's parts.
  const theirs = await serve(portFile, host, login, servers)
  const member = await open(theirs + '/?project=' + project)
  await member.locator('#workspace-home').click()
  await member.getByRole('button', { name: 'DevOps · Calculator' }).click()
  const box = member.getByLabel('Message DevOps')
  await box.fill('What do we have?')
  await box.press('Enter')
  await member.getByText("Your project has this server's own dev target.").waitFor()
  await views(member, theirs, 'admin', () => member.getByText("Your project has this server's own dev target.").waitFor())
  const seen = await member.locator('body').innerText()
  for (const hidden of ['Invoices', 'bench', '100.64.0.9', 'Let the server connect']) assert(!seen.includes(hidden), hidden)
  await member.close()

  // The owner: the card names what is approved, and one tap does the rest.
  const owner = await open(local + '/?ops=1')
  const card = owner.getByRole('region', { name: 'Connection to bench' })
  await card.getByText(/^SHA256:/).waitFor()
  await card.getByText('sfdev', { exact: true }).waitFor()
  await views(owner, local, 'trust', () => card.waitFor())
  await owner.goto(local + '/?project=' + project + '&tab=admin&admin=Server')
  await owner.getByRole('region', { name: 'Connection to bench' }).waitFor()
  await views(owner, local, 'trust-server', () => owner.getByRole('region', { name: 'Connection to bench' }).waitFor())
  await owner.goto(local + '/?ops=1')
  await card.getByRole('button', { name: 'Approve' }).click()
  await owner.getByText('bench is ready.', { exact: false }).waitFor()
  assert.equal(await card.count(), 0)
  await views(owner, local, 'ready', () => owner.getByText('bench is ready.', { exact: false }).waitFor())
  assert.deepEqual(issues, [])
} catch (e) {
  if (process.env.SF_SCREENSHOTS) for (const [n, p] of browser.contexts().flatMap(c => c.pages()).entries())
    await p.screenshot({ path: process.env.SF_SCREENSHOTS + '/ops-limits-failed-' + n + '.png' })
  throw e
} finally {
  await browser.close()
  for (const s of servers) await s.close()
}
