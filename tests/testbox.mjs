// Run only through integration.py --testbox-ui on the disposable local host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, json] = process.argv.slice(2)
const { project } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const server = local + '/?project=' + project + '&tab=admin&admin=Server'
const environments = local + '/?project=' + project + '&tab=admin&admin=Environments'
const desktop = { width: 1280, height: 900 }
const phone = { width: 390, height: 844 }

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
const page = await browser.newPage({ viewport: desktop, reducedMotion: 'reduce' })
page.setDefaultTimeout(7500)
page.on('pageerror', e => issues.push(e.message))
await page.route(/^https?:\/\/(?!127\.0\.0\.1:)/, route => { issues.push(route.request().url()); return route.abort() })

async function shot(name) {
  if (process.env.SF_SCREENSHOTS) {
    await page.evaluate(() => document.fonts.ready)
    const card = block().locator('xpath=ancestor::article')
    await card.scrollIntoViewIfNeeded()
    await card.screenshot({ path: process.env.SF_SCREENSHOTS + '/testbox-' + name + '.png', animations: 'disabled' })
  }
}
async function theme(value) {
  const res = await page.request.post(local + '/api/preferences', { data: { theme: value } })
  assert(res.ok())
  await page.reload()
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
const block = () => page.getByRole('region', { name: 'Test box Test box' })
async function noOverflow() {
  const wide = await page.locator('main, article, section').evaluateAll(rows =>
    rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.getAttribute('aria-label') || el.className))
  assert.deepEqual(wide, [], 'horizontal overflow at ' + page.viewportSize().width)
}
async function views(name) {
  for (const [mode, size] of [['Light', desktop], ['Dark', desktop], ['Light', phone]]) {
    await page.setViewportSize(size)
    await theme(mode)
    await block().waitFor()
    await noOverflow()
    await shot(name + '-' + mode.toLowerCase() + (size === phone ? '-phone' : ''))
  }
  await page.setViewportSize(desktop)
}

try {
  if (phase === 'look') {
    await page.goto(server)
    const card = block()
    await card.getByText('Test box · Rolling', { exact: true }).waitFor()
    await card.getByText('Needs a look', { exact: true }).waitFor()
    await card.getByText('Box left changes after a run.', { exact: true }).waitFor()
    await card.getByText('Review', { exact: true }).click()
    await card.getByText('package added: nginx 1.24', { exact: true }).waitFor()
    await card.getByText("Agent's note: nginx was installed before this run", { exact: true }).waitFor()
    await page.getByRole('button', { name: 'Server' }).locator('.badge').waitFor()
    assert.equal(await card.locator('a').count(), 0, 'no help links in the block')
    await views('look')
    await card.getByRole('button', { name: 'Clean up with DevOps' }).click()
    const message = page.getByLabel('Message DevOps')
    await message.waitFor()
    await page.waitForFunction(() => document.querySelector('textarea[aria-label="Message DevOps"]')?.value)
    assert.equal(await message.inputValue(), 'Test box Test box has changes left after a run. Help me clean it up.')
    await page.goto(server)
    await block().getByRole('button', { name: 'Accept as normal' }).click()
    await block().getByText('Idle', { exact: true }).waitFor()
    await block().getByText(/^Accepted as normal · \d+ min ago$/).waitFor()
    console.log('✓ Needs a look shows the review and both choices; Accept returns the box to Idle')
  } else {
    await page.goto(server)
    const card = block()
    await card.getByText(/^In use · DEV · Installer check · \d+ min left$/).waitFor()
    await card.getByText('1 waiting', { exact: true }).waitFor()
    await card.getByText('Invoices · local · installer check', { exact: true }).waitFor()
    await card.getByRole('button', { name: 'Release' }).waitFor()
    await views('owner-in-use')
    await page.goto(environments)
    const mine = block()
    await mine.getByText(/^Another project · \d+ min left$/).waitFor()
    assert.doesNotMatch(await mine.innerText(), /Installer check|Invoices|installer check|local/)
    assert.equal(await mine.getByRole('button').count(), 0, 'project admins see state only')
    await views('another-project')
    console.log('✓ The owner sees the holder; another project sees only that it is held and for how long')
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
