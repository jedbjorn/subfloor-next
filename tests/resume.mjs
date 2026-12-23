// Run via integration.py --resume while a turn waits at a usage limit. Work
// that went on after a restart says so in one quiet line; a paused turn is
// calm, and another model picked in the composer carries it on.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project, build, jobs, waiting] = process.argv.slice(2)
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
const chat = id => page.goto(url + '/?project=' + project + '&conversation=' + id)

try {
  for (const theme of ['Light', 'Dark']) {
    const response = await page.request.post(url + '/api/preferences', { data: { theme } })
    assert(response.ok(), await response.text())
    const lower = theme.toLowerCase()
    await chat(build)
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
    const line = page.getByText('Resumed after a restart', { exact: true })
    await line.waitFor()
    assert.equal(await line.count(), 1)
    await line.scrollIntoViewIfNeeded()
    await shot('resumed-' + lower)
    await chat(jobs)
    await page.getByLabel('Passed · Restarted').first().waitFor()
    await page.getByLabel('Passed · Restarted').first().scrollIntoViewIfNeeded()
    await shot('job-restarted-' + lower)
    await chat(waiting)
    const pause = page.getByRole('group', { name: 'Usage limit' })
    await pause.waitFor()
    assert.deepEqual(await pause.getByRole('button').allInnerTexts(), ['Continue…', 'Stop waiting'])
    assert.equal(await page.locator('article.reply').getByText(/^Paused: Codex usage limit until .* It goes on by itself then/).count(), 1)
    assert.equal(await page.getByText('Resumed after').count(), 0)
    assert.equal(await page.locator('.threads [aria-current="true"] [data-status="blocked"]').count(), 0, 'calm in the list')
    await shot('paused-' + lower)
    await page.setViewportSize({ width: 390, height: 844 })
    await shot('paused-phone-' + lower)
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'fits a phone')
    await page.setViewportSize({ width: 1366, height: 900 })
  }
  await page.getByRole('button', { name: 'Choose lead model' }).click()
  await page.getByRole('combobox', { name: 'Provider', exact: true }).selectOption('claude')
  await page.locator('.picker').getByRole('combobox', { name: 'Model', exact: true }).selectOption('sonnet')
  await page.locator('.picker').getByRole('button', { name: /^Apply|^Use/ }).click()
  await page.getByText('switched by you', { exact: true }).waitFor()
  assert.deepEqual(issues, [])
} catch (e) {
  await shot('failure')
  throw e
} finally { await browser.close() }
console.log('✓ One quiet line after a restart, a calm paused turn in light, dark and on a phone, and a pick in the composer carries it on')
