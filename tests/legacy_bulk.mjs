// Driven by tests/legacy_ui.py after legacy.mjs: a large synthetic v1 import into
// an empty project, then bulk-accept the imported proposals and the Docs toggle.
import { strict as assert } from 'node:assert'
import { createRequire } from 'node:module'
import { existsSync } from 'node:fs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, input] = process.argv.slice(2)
const { project, source, decisions, lists } = JSON.parse(input)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args:['--disable-dev-shm-usage','--disable-gpu'] })
const page = await browser.newPage({ viewport: { width: 1440, height: 980 } })
const issues = []
const button = name => page.getByRole('button', { name, exact: true })
const dialog = page.getByRole('dialog')
const cards = page.locator('article.record')
const pending = decisions + 2
async function theme(value) {
  assert((await page.request.post(origin + '/api/preferences', { data: { theme: value } })).ok())
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
// Light and dark at desktop width, and a phone width in light.
async function shots(name, prepare = async () => {}) {
  if (!process.env.SF_SCREENSHOTS) return
  for (const [look, size] of [['light', [1440, 980]], ['dark', [1440, 980]], ['phone', [390, 844]]]) {
    await theme(look === 'dark' ? 'Dark' : 'Light')
    await page.setViewportSize({ width: size[0], height: size[1] })
    await prepare()
    await page.waitForTimeout(600)  // colors fade on a theme change
    assert(await page.locator('main, .page-body, .surface').evaluateAll(nodes =>
      nodes.every(el => el.scrollWidth <= el.clientWidth + 1)), name + ' ' + look + ' overflows')
    await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/bulk-' + name + '-' + look + '.png' })
  }
  await page.setViewportSize({ width: 1440, height: 980 })
}
try {
  page.setDefaultTimeout(10000)
  page.on('pageerror', e => issues.push(e.message))
  page.on('dialog', async d => { issues.push('Unexpected dialog'); await d.dismiss() })
  const posts = []
  page.on('request', r => { if (r.method() === 'POST' && r.url().includes('/decisions/accept')) posts.push(r) })
  await page.goto(origin + '/?project=' + project)
  await button('Admin').click()
  await button('Import from v1').click()
  await page.locator('input[type=file]').setInputFiles(source)
  await button('Import records').click()
  await button('Confirm import').click()
  await button('Undo import').waitFor()

  // The finish screen: what landed, and the two next steps.
  await page.getByText(/^Imported 4 features, \d+ docs, 343 decisions and 202 flags\.$/).waitFor()
  await page.getByText(pending + ' decisions need your OK. 136 task lists hidden in Docs.').waitFor()
  await button('Review decisions').waitFor()
  await button('Open Docs').waitFor()
  await shots('finish')

  // Decisions: the whole imported set in one pass.
  await button('Review decisions').click()
  await page.getByRole('combobox', { name: 'Decision status' }).waitFor()
  assert.equal(await page.getByLabel('Decision status').inputValue(), 'imported')
  assert.equal(new URL(page.url()).searchParams.get('filter'), 'imported')
  await cards.first().waitFor()
  assert.equal(await cards.count(), pending)
  const bar = page.locator('.bulk')
  await bar.getByText('Select all ' + pending + ' proposed').waitFor()
  const boxes = cards.locator('input[type=checkbox]')
  await boxes.nth(0).click()
  await boxes.nth(4).click({ modifiers: ['Shift'] })
  await bar.getByText('5 of ' + pending + ' selected').waitFor()
  await boxes.nth(2).click()
  await bar.getByText('4 of ' + pending + ' selected').waitFor()
  await button('Accept 4').waitFor()
  await shots('selection', async () => { await page.locator('.page-body').evaluate(el => { el.scrollTop = 0 }) })
  // A search narrows what "all" means.
  await page.getByLabel('Search decisions').fill('Bulk ruling 5:')
  await bar.getByText(/^(Select all 1 proposed|1 of 1 selected)$/).waitFor()  // one match: nothing hidden is selected
  await page.getByLabel('Search decisions').fill('')
  await bar.getByText('4 of ' + pending + ' selected').waitFor()
  // From a partial selection the box completes it. Clear starts over.
  await bar.locator('input').click()
  await bar.getByText(pending + ' of ' + pending + ' selected').waitFor()
  await bar.getByRole('button', { name: 'Clear' }).click()
  await bar.getByText('Select all ' + pending + ' proposed').waitFor()
  await bar.locator('input').check()
  await bar.getByText(pending + ' of ' + pending + ' selected').waitFor()
  await button('Accept ' + pending).click()
  await dialog.getByText('Accept ' + pending + ' decisions?').waitFor()
  await dialog.getByText('Agents may receive these decisions.').waitFor()
  await dialog.getByText('The v1 import can’t be undone afterward.').waitFor()
  await shots('confirm')
  await button('Cancel').click()
  assert.equal(posts.length, 0)
  await button('Accept ' + pending).click()
  await dialog.getByRole('button', { name: 'Accept ' + pending, exact: true }).click()
  await page.getByText('Accepted ' + pending + '.').waitFor()
  assert.equal(posts.length, 1)
  assert.deepEqual(Object.keys(posts[0].postDataJSON()), ['ids'])
  assert.equal(posts[0].postDataJSON().ids.length, pending)
  await bar.waitFor({ state: 'detached' })
  assert.equal(await cards.locator('[data-status=done]', { hasText: 'Active' }).count(), pending)
  // Nothing left to accept, and the finish screen reflects it.
  await button('Admin').click()
  await button('Import from v1').click()
  await page.getByText(/^Imported 4 features/).waitFor()
  assert.equal(await button('Review decisions').count(), 0)
  await page.getByText('136 task lists hidden in Docs.').waitFor()

  // Docs: the real documents first, task lists a click away.
  await button('Open Docs').click()
  const entries = page.locator('aside[aria-label="Documents"] .list button')
  const note = page.locator('.lists')
  await note.getByText('136 task lists hidden').waitFor()
  const before = await entries.count()
  await shots('docs')
  await note.getByRole('button', { name: 'Show' }).click()
  await note.getByText('136 task lists shown').waitFor()
  assert.equal(await entries.count(), before + 136)
  await note.getByRole('button', { name: 'Hide' }).click()
  assert.equal(await entries.count(), before)
  // A search that matches a task list says so rather than hiding it silently.
  await page.getByLabel('Search docs').or(page.getByRole('searchbox')).first().fill('Plan 134')
  await note.getByText(/^1 task list hidden/).waitFor()
  assert.deepEqual(issues, [])
  console.log('✓ Finish summary, imported filter, shift-range and select-all bulk accept with one confirm, task lists hidden with a count and toggle', decisions)
} catch (error) {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/bulk-failure.png' })
  console.error(issues)
  throw error
} finally {
  await browser.close()
}
