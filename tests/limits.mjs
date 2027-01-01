// Run via integration.py --limits while a sprint's DEV step waits at a usage
// limit, and after another sprint moved to its fallback. A pause reads as
// needs-you everywhere; the switch control picks from the live lists.
import { controls } from './controls.mjs'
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
// The pause is one line: Continue… and, with a known reset, waiting. The
// picker opens in the shared dialog and offers models from the lists only.
async function choices(root) {
  const pause = root.getByRole('group', { name: 'Usage limit' })
  await pause.waitFor()
  assert.deepEqual(await pause.getByRole('button').allInnerTexts(), ['Continue…', 'Wait for the reset'])
  assert.equal(await pause.locator('select').count(), 0, 'no picker in place')
  const box = await pause.boundingBox()
  assert(box.height < 48, 'one line: ' + box.height)
  return pause
}
async function picker(pause, fresh = true) {
  await pause.getByRole('button', { name: 'Continue…' }).click()
  const dialog = page.getByRole('dialog', { name: 'Continue DEV on another model' })
  await dialog.waitFor()
  // A pick made earlier on this page is kept.
  if (fresh) assert(await dialog.getByRole('button', { name: 'Continue with this model' }).isDisabled())
  const provider = dialog.getByRole('combobox', { name: 'Provider' })
  assert.deepEqual(await provider.locator('option').allInnerTexts(), ['Codex', 'Claude Code', 'OpenCode'])
  const models = dialog.getByRole('combobox', { name: 'Model' })
  await provider.selectOption('codex')
  assert((await models.locator('option').count()) > 1, 'listed models')
  assert.equal(await dialog.getByRole('combobox', { name: 'Reasoning effort' }).count(), 1)
  // OpenCode's models are the vault's, as the preset editor lists them, each with OpenCode's own levels.
  await provider.selectOption('opencode')
  assert.deepEqual(await models.locator('option').allInnerTexts(), ['Choose a model', 'demo/office-8107', 'demo/office-8108'])
  assert.equal(await dialog.getByRole('combobox', { name: 'Reasoning effort' }).count(), 0)
  await models.selectOption('demo/office-8108')
  assert(await dialog.getByRole('button', { name: 'Continue with this model' }).isEnabled())
  assert.equal(await dialog.locator('input[type="text"]').count(), 0, 'no typed model')
  return dialog
}

try {
  for (const theme of ['Light', 'Dark']) {
    await post('preferences', { theme })
    const lower = theme.toLowerCase()
    await page.goto(url + '/?project=' + project + '&tab=sprints')
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
    const card = page.locator('.board article').filter({ hasText: line })
    await calm(card, 'sprint card')
    const pause = await choices(card)
    assert.equal(await card.getByRole('button', { name: 'Reply in chat' }).count(), 0)
    await shot('limit-board-' + lower)
    const dialog = await picker(pause)
    await shot('limit-continue-' + lower)
    await dialog.getByRole('button', { name: 'Cancel' }).click()
    await dialog.waitFor({ state: 'detached' })
    const tall = (await card.boundingBox()).height
    await card.getByRole('button', { name: 'Switch model' }).click()
    const change = page.getByRole('dialog', { name: 'Switch model' })
    await change.waitFor()
    await controls(page)
    assert.equal((await card.boundingBox()).height, tall, 'nothing expands on the card')
    assert.deepEqual(await change.getByRole('combobox', { name: 'Seat' }).locator('option').allInnerTexts(), ['DEV', 'REV'])
    await change.getByRole('combobox', { name: 'Provider' }).selectOption('claude')
    await change.getByRole('combobox', { name: 'Model' }).selectOption('haiku')
    assert.deepEqual(await change.getByRole('combobox', { name: 'Reasoning effort' }).locator('option').allInnerTexts(), ['Default effort', 'low'])
    await change.getByRole('combobox', { name: 'Seat' }).selectOption('REV')
    assert.deepEqual(await change.getByRole('combobox', { name: 'Provider' }).locator('option').allInnerTexts(), ['Codex', 'Claude Code', 'OpenCode'])
    await shot('limit-switch-' + lower)
    await change.getByRole('button', { name: 'Cancel' }).click()
    await change.waitFor({ state: 'detached' })

    // A phone-width board: the paused card stays short and the picker fits.
    await page.setViewportSize({ width: 390, height: 844 })
    await card.scrollIntoViewIfNeeded()
    await choices(card)
    await shot('limit-board-narrow-' + lower)
    const narrow = await picker(card.getByRole('group', { name: 'Usage limit' }), false)
    const fit = await narrow.boundingBox()
    assert(fit.width <= 390, 'dialog fits: ' + fit.width)
    await shot('limit-continue-narrow-' + lower)
    await narrow.getByRole('button', { name: 'Cancel' }).click()
    await page.setViewportSize({ width: 1366, height: 900 })

    await page.goto(url + '/?project=' + project + '&review=' + run)
    await page.getByText(line).first().waitFor()
    await choices(page.locator('body'))
    await calm(page.locator('body'), 'review')
    const summary = page.locator('.timeline summary')
    if (!(await page.locator('.timeline .history').count())) await summary.first().click()
    await page.locator('.timeline .history').waitFor()
    assert.equal(await page.locator('.timeline li.stopped').count(), 0)
    assert.equal(await page.locator('.timeline li.paused').count(), 1)
    await shot('limit-review-' + lower)
    await page.getByRole('button', { name: 'Switch model' }).click()
    await page.getByRole('dialog', { name: 'Switch model' }).waitFor()
    await page.getByRole('dialog', { name: 'Switch model' }).getByRole('button', { name: 'Cancel' }).click()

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
  console.log('✓ A usage-limit pause reads as needs-you on the board, review, timeline and Check in, in light and dark; picks come from the lists in a dialog, at full and phone width')
} finally {
  await browser.close()
}
