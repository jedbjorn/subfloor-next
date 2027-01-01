// Run via integration.py --conductor with SF_SCREENSHOTS set: the sprint card,
// its run page and its timeline, in light and dark, at one moment of the
// work (before and after a restart, finished, or as a record without steps).
import { strict as assert } from 'node:assert'
import { launch, settled } from './page.mjs'

const [port, project, run, label] = process.argv.slice(2)
const url = 'http://127.0.0.1:' + port
const browser = await launch()
const page = await browser.newPage({ viewport: { width: 1366, height: 900 } })
const issues = []
page.on('pageerror', e => issues.push(e.message))
page.setDefaultTimeout(15000)
const shot = async (name, view = page) => {
  await settled(page)
  await view.screenshot({ path: process.env.SF_SCREENSHOTS + '/conductor-' + label + '-' + name + '.png', animations: 'disabled' })
}
const post = async (path, data) => {
  const response = await page.request.post(url + '/api/' + path, { data })
  assert(response.ok(), await response.text())
}

try {
  for (const theme of ['Light', 'Dark']) {
    await post('preferences', { theme })
    const lower = theme.toLowerCase()
    await page.goto(url + '/?project=' + project + '&tab=sprints')
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
    const card = page.locator('.board article').filter({ hasText: 'Add the two invoice amounts' }).first()
    await card.waitFor()
    // One sprint, however many steps ran inside it.
    assert.equal(await page.locator('.board article').filter({ hasText: 'Add the two invoice amounts' }).count(), 1)
    await shot('card-' + lower)

    await page.goto(url + '/?project=' + project + '&review=' + run)
    await page.locator('.timeline').first().waitFor()
    await shot('run-' + lower)
    // The timeline reads the same whether its steps ran as one turn or as
    // child runs: open it if it is closed.
    const timeline = page.locator('.timeline').first()
    if (!(await timeline.locator('.history').first().isVisible())) {
      await timeline.locator('summary').first().click()
    }
    await timeline.locator('.history').first().waitFor()
    await shot('timeline-' + lower, timeline)
  }
  await post('preferences', { theme: 'Light' })
  assert.deepEqual(issues, [])
  console.log('✓ Sprint card, run page and timeline (' + label + ') in light and dark')
} finally {
  await browser.close()
}
