// Driven by integration.py --parallel: a sprint's units side by side on the
// board, in the review and in Check in. Light, dark and phone, with
// screenshots when SF_SCREENSHOTS is set.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, run, name, pull } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const issues = []
const views = [['Light', 1400, 1000, ''], ['Dark', 1400, 1000, ''], ['Light', 390, 844, '-phone']]
try {
  // The running view holds a model turn: one quick look.
  for (const [theme, width, height, suffix] of name === 'running' ? views.slice(0, 1) : views) {
    const page = await browser.newPage({ viewport: { width, height } })
    page.setDefaultTimeout(10000)
    page.on('pageerror', e => issues.push(e.message))
    await page.route('**/*', route => {
      if (new URL(route.request().url()).origin === origin) return route.continue()
      issues.push(route.request().url())
      return route.abort()
    })
    const shot = async part => {
      const wide = await page.locator('.unit-runs li, .assignment').evaluateAll(rows =>
        rows.filter(el => el.getBoundingClientRect().right > innerWidth + 1).map(el => el.className))
      assert.deepEqual(wide, [], part + theme + suffix)
      if (process.env.SF_SCREENSHOTS)
        await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/units-${name}-${part}-${theme.toLowerCase()}${suffix}.png`, animations: 'disabled' })
    }
    assert((await page.request.post(origin + '/api/preferences', { data: { theme } })).ok())
    for (const [part, at] of [['board', '&tab=sprints'], ['review', '&review=' + run]]) {
      await page.goto(origin + '/?project=' + project + at)
      await page.locator('[data-theme=' + theme + ']').first().waitFor()
      const list = page.locator('.unit-runs').first()
      const unit = n => list.locator('li[data-unit="' + n + '"]')
      await unit(1).waitFor()
      if (name === 'waits') {
        await unit(2).getByRole('button', { name: 'Merge when ready' }).waitFor()
        const says = async (n, ...words) => { for (const w of words) await unit(n).getByText(w, { exact: false }).first().waitFor() }
        await says(1, 'Import the rates', 'Done')
        await says(2, 'Ready to merge', 'PR #' + pull, 'Waits for you to merge #' + pull)
        await says(3, 'Which currency is the default?')
        await unit(3).getByLabel('Question for you').waitFor()
        await unit(3).getByRole('button', { name: 'Answer', exact: true }).waitFor()
        await says(4, 'Not started', 'Starts when you merge #' + pull)
      }
      await list.scrollIntoViewIfNeeded()
      await shot(part)
    }
    if (name === 'waits') {
      await page.getByRole('button', { name: 'Check in', exact: true }).click()
      const panel = page.getByRole('dialog', { name: 'Check in' })
      await panel.getByText('PR #' + pull + ' · Ready to merge · starts unit 4').waitFor()
      // Reached by the pointer, not covered by the card's own link.
      await panel.getByRole('button', { name: 'Merge when ready' }).first().click({ trial: true })
      await shot('checkin')
    }
    await page.close()
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
