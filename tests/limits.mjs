// Run via integration.py --limits while a sprint's DEV step waits at a usage
// limit, and after another sprint moved to its fallback. A pause reads as
// needs-you everywhere; the switch control picks from the live lists.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project, run, fell] = process.argv.slice(2)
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
const line = /DEV paused: Claude Code usage limit until/
async function calm(root, where) {
  await root.locator('[data-status="you"]').first().waitFor()
  assert.equal(await root.locator('[data-status="blocked"]').count(), 0, where + ': blocked sign')
  assert.equal(await root.locator('[role="progressbar"] .stopped').count(), 0, where + ': stopped step')
}
// The pause offers a model from the list and, with a known reset, waiting.
async function choices(root) {
  const pause = root.getByRole('group', { name: 'Usage limit' })
  await pause.waitFor()
  assert.deepEqual(await pause.getByRole('button').allInnerTexts(), ['Continue with this model', 'Wait for the reset'])
  assert(await pause.getByRole('button', { name: 'Continue with this model' }).isDisabled())
  const models = pause.getByRole('combobox', { name: 'Model' })
  assert((await models.locator('option').count()) > 1, 'listed models')
  assert.equal(await pause.locator('input[type="text"]').count(), 0, 'no typed model')
  return pause
}

try {
  for (const theme of ['Light', 'Dark']) {
    await post('preferences', { theme })
    const lower = theme.toLowerCase()
    await page.goto(url + '/?project=' + project + '&tab=sprints')
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
    const card = page.locator('.board article').filter({ hasText: line })
    await calm(card, 'sprint card')
    await choices(card)
    assert.equal(await card.getByRole('button', { name: 'Reply in chat' }).count(), 0)
    await card.getByRole('button', { name: 'Switch model' }).click()
    const change = card.getByRole('group', { name: 'Switch model' })
    await change.waitFor()
    assert.deepEqual(await change.getByRole('combobox', { name: 'Seat' }).locator('option').allInnerTexts(), ['DEV', 'REV'])
    await change.getByRole('combobox', { name: 'Provider' }).selectOption('claude')
    await change.getByRole('combobox', { name: 'Model' }).selectOption('haiku')
    assert.deepEqual(await change.getByRole('combobox', { name: 'Effort' }).locator('option').allInnerTexts(), ['Default effort', 'low'])
    await shot('limit-board-' + lower)
    await change.getByRole('button', { name: 'Close' }).click()

    await page.goto(url + '/?project=' + project + '&review=' + run)
    await page.getByText(line).first().waitFor()
    await choices(page.locator('body'))
    await calm(page.locator('body'), 'review')
    const summary = page.locator('.timeline summary')
    if (!(await page.locator('.timeline .history').count())) await summary.first().click()
    await page.locator('.timeline .history').waitFor()
    assert.equal(await page.locator('.timeline li.stopped').count(), 0)
    assert.equal(await page.locator('.timeline li.paused').count(), 1)
    await page.getByRole('button', { name: 'Switch model' }).click()
    await page.getByRole('group', { name: 'Switch model' }).waitFor()
    await shot('limit-review-' + lower)

    // The step that moved to the fallback names its model and why.
    await page.goto(url + '/?project=' + project + '&review=' + fell)
    const timeline = page.locator('.timeline')
    if (!(await page.locator('.timeline .history').count())) await timeline.locator('summary').click()
    await timeline.getByText('fallback after limit').waitFor()
    await timeline.locator('li', { hasText: 'fallback after limit' }).getByText(/Claude Code · sonnet/).waitFor()
    await shot('limit-fallback-' + lower)

    await page.goto(url + '/?project=' + project + '&tab=sprints')
    await page.getByRole('button', { name: 'Check in' }).click()
    const panel = page.getByRole('dialog', { name: 'Check in' })
    const item = panel.locator('article').filter({ hasText: line }).first()
    await choices(item)
    assert.equal(await item.locator('[data-status="blocked"]').count(), 0)
    assert.equal(await item.getByRole('button', { name: /Reply in chat/ }).count(), 0)
    await page.waitForTimeout(1000)
    await shot('limit-checkin-' + lower)
  }
  assert.deepEqual(issues, [])
  console.log('✓ A usage-limit pause reads as needs-you on the board, review, timeline and Check in, in light and dark; picks come from the lists')
} finally {
  await browser.close()
}
