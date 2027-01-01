// Driven by integration.py --parallel: a sprint's units side by side on the
// board and in the review. Light, dark and phone, with
// screenshots when SF_SCREENSHOTS is set.
import { strict as assert } from 'node:assert'
import { launch } from './page.mjs'
const [port, payload] = process.argv.slice(2)
const { project, run, name } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const browser = await launch()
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
    // A finished sprint is one line on the board.
    for (const [part, at] of [['board', '&tab=sprints'], ['review', '&review=' + run]].slice(name === 'earlier' ? 1 : 0)) {
      await page.goto(origin + '/?project=' + project + at)
      await page.locator('[data-theme=' + theme + ']').first().waitFor()
      const list = page.locator('.unit-runs').first()
      const unit = n => list.locator('li[data-unit="' + n + '"]')
      await unit(1).waitFor()
      if (name === 'waits') {
        const says = async (n, ...words) => { for (const w of words) await unit(n).getByText(w, { exact: false }).first().waitFor() }
        await says(1, 'Import the rates', 'Done')
        await says(2, 'Show the totals', 'Done')
        await says(3, 'Which currency is the default?')
        await unit(3).getByLabel('Question for you').waitFor()
        await unit(3).getByRole('button', { name: 'Answer', exact: true }).waitFor()
        await says(4, 'Not started', 'Starts after unit 3')
      }
      if (name === 'earlier') {
        await list.locator('[aria-valuetext="3 of 3 units done"]').waitFor()
        for (const title of ['Note one', 'Note three']) await list.getByText(title).first().waitFor()
      }
      await list.scrollIntoViewIfNeeded()
      await shot(part)
    }
    await page.close()
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
