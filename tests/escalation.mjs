// Run via integration.py --escalation while a sprint waits at a review check-in.
// Waiting on the operator reads as needs-you everywhere, never as a failure.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project, run] = process.argv.slice(2)
const url = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const page = await browser.newPage({ viewport: { width: 1366, height: 900 } })
const issues = []
page.on('pageerror', e => issues.push(e.message))
page.setDefaultTimeout(15000)
const shot = async name => {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png' })
}
const post = async (path, data) => {
  const response = await page.request.post(url + '/api/' + path, { data })
  assert(response.ok(), await response.text())
}
// Nothing in view may use the red stop sign or a stopped step for this run.
async function calm(root, where, you = true) {
  if (you) await root.locator('[data-status="you"]').first().waitFor()
  assert.equal(await root.locator('[data-status="blocked"]').count(), 0, where + ': blocked sign')
  assert.equal(await root.locator('[role="progressbar"] .stopped').count(), 0, where + ': stopped step')
}

try {
  for (const theme of ['Light', 'Dark']) {
    await post('preferences', { theme })
    const lower = theme.toLowerCase()
    await page.goto(url + '/?project=' + project + '&tab=sprints')
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
    const card = page.locator('.board article').filter({ hasText: 'Round 5 of review ended without approval' })
    await calm(card, 'sprint card')
    assert.equal(await card.getByRole('button', { name: 'Reply in chat' }).count(), 0)
    await shot('escalation-board-' + lower)

    await page.goto(url + '/?project=' + project + '&review=' + run)
    const asked = page.getByRole('group', { name: 'Round 5 of review' })
    await asked.waitFor()
    assert.deepEqual(await asked.getByRole('button').allInnerTexts(), ['Keep going', 'Stop here'])
    await calm(page.locator('body'), 'review')
    const summary = page.locator('.timeline summary')
    if (await summary.count()) {
      await summary.first().click()
      await page.locator('.timeline .history').waitFor()
      await calm(page.locator('.timeline'), 'timeline', false)
      assert.equal(await page.locator('.timeline [data-status="failed"]').count(), 0)
    }
    await shot('escalation-review-' + lower)

    await page.goto(url + '/?project=' + project + '&tab=sprints')
    await page.getByRole('button', { name: 'Check in' }).click()
    const panel = page.getByRole('dialog', { name: 'Check in' })
    const item = panel.locator('article').filter({ hasText: 'Round 5 of review ended without approval' }).first()
    await item.getByRole('group', { name: 'Round 5 of review' }).waitFor()
    assert.equal(await item.locator('[data-status="blocked"]').count(), 0)
    assert.equal(await item.getByRole('button', { name: /Reply in chat/ }).count(), 0)
    // Let the panel finish sliding in before the picture.
    await page.waitForTimeout(1000)
    await shot('escalation-checkin-' + lower)
  }
  assert.deepEqual(issues, [])
  console.log('✓ A review check-in reads as needs-you on the board, review, timeline and Check in, in light and dark')
} finally {
  await browser.close()
}
