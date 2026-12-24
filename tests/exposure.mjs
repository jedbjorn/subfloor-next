// Run only through integration.py --exposure on the disposable local host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, json] = process.argv.slice(2)
const { project, entry } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, reducedMotion: 'reduce' })
page.setDefaultTimeout(10000)
page.on('pageerror', e => issues.push(e.message))

async function shot(name) {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/exposure-' + name + '.png', animations: 'disabled' })
}
async function theme(value) {
  const res = await page.request.post(local + '/api/preferences', { data: { theme: value } })
  assert(res.ok())
  await page.reload()
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
const panel = () => page.getByRole('dialog', { name: 'Check in' })
const section = () => panel().getByRole('region', { name: 'Exposed secrets' })
async function checkIn() {
  await page.getByRole('button', { name: 'Check in' }).click()
  await section().waitFor()
}

try {
  await page.goto(local + '/?project=' + project)
  for (const [look, size] of [['Light', 'wide'], ['Dark', 'wide'], ['Dark', 'phone']]) {
    if (size === 'phone') await page.setViewportSize({ width: 390, height: 844 })
    await theme(look)
    if (phase === 'open') {
      // The red count in the header opens Check in.
      await page.locator('header .tools').getByText(/need(s)? attention now/).first().waitFor({ state: 'attached' })
    }
    await checkIn()
    const cards = section().locator('article')
    if (phase === 'open') {
      await section().getByText('Key exposed to an agent. Rotate ' + entry + '.').waitFor()
      await section().getByText(/^Possible GitHub token seen in chat .+ \(written by the agent\)\.$/).first().waitFor()
      assert((await cards.count()) >= 5)
      assert.equal(await section().getByRole('button', { name: 'Mark handled' }).count(), await cards.count())
    } else {
      await section().getByText('Closed by rotation').first().waitFor()
      await section().getByText('Handled by local').first().waitFor()
    }
    if (phase === 'open') await cards.filter({ hasText: 'Delete the old key at' }).scrollIntoViewIfNeeded()
    await shot(phase + '-' + look.toLowerCase() + '-' + size)
    await page.keyboard.press('Escape')
    await panel().waitFor({ state: 'detached' })
  }
  if (phase === 'open') {
    // Rotate goes straight to that entry's Rotate in the vault.
    await page.setViewportSize({ width: 1280, height: 900 })
    await checkIn()
    const card = section().locator('article', { hasText: 'Rotate ' + entry + '.' })
    // The old key has to go at the provider too: its page, in a new tab.
    await card.getByText('Delete the old key at OpenAI too.').waitFor()
    assert.deepEqual(await card.getByRole('link', { name: 'OpenAI' }).evaluate(a => [a.href, a.target, a.rel]),
      ['https://platform.openai.com/api-keys', '_blank', 'noopener noreferrer'])
    await card.getByRole('button', { name: 'Rotate' }).click()
    const dialog = page.getByRole('dialog', { name: 'Rotate ' + entry })
    await dialog.waitFor()
    assert.match(page.url(), /global=vault/)
    await shot('rotate-dialog')
    await page.keyboard.press('Escape')
    await dialog.waitFor({ state: 'detached' })
    // The turn where it happened carries a small mark.
    await page.goto(local + '/?project=' + project)
  }
  assert.deepEqual(issues, [])
  console.log('✓ Exposure notices in the browser: ' + phase)
} finally {
  await browser.close()
}
