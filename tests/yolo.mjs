// Run via integration.py --yolo with SF_SCREENSHOTS set, after a YOLO sprint
// concluded: the launch toggle, the card's mark and the "Liberties taken"
// section on the run page, in light and dark.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project, run] = process.argv.slice(2)
const url = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const issues = []
const shot = async (page, name) => {
  await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png' })
}
const post = async (page, path, data) => {
  const response = await page.request.post(url + '/api/' + path, { data })
  assert(response.ok(), await response.text())
}

try {
  for (const [width, height, size] of [[1366, 900, ''], [390, 844, '-phone']]) {
    const page = await browser.newPage({ viewport: { width, height } })
    page.on('pageerror', e => issues.push(e.message))
    page.setDefaultTimeout(15000)
    for (const theme of ['Light', 'Dark']) {
      await post(page, 'preferences', { theme })
      const lower = theme.toLowerCase() + size
      await page.goto(url + '/?project=' + project + '&tab=sprints')
      await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
      const card = page.locator('.board article').filter({ has: page.locator('small.yolo') }).first()
      await card.waitFor()
      assert.equal(await card.locator('small.yolo').innerText(), 'YOLO')
      await card.scrollIntoViewIfNeeded()
      await shot(page, 'yolo-card-' + lower)

      await page.getByRole('button', { name: 'Start sprint' }).click()
      const dialog = page.getByRole('dialog', { name: 'Start sprint' })
      const toggle = dialog.getByRole('checkbox', { name: 'YOLO' })
      await toggle.waitFor()
      assert.equal(await toggle.isChecked(), false)
      await dialog.getByText('Deliver without stopping to ask. Runs with Full access.').waitFor()
      await toggle.check()
      await dialog.getByText('sign-ins and round 8 still ask').waitFor()
      await toggle.scrollIntoViewIfNeeded()
      await shot(page, 'yolo-launch-' + lower)
      await dialog.getByRole('button', { name: 'Cancel' }).click()

      await page.goto(url + '/?project=' + project + '&review=' + run)
      const section = page.getByRole('region', { name: 'Liberties taken' })
      await section.waitFor()
      assert.equal(await section.locator('li').count(), 3)
      const words = await section.innerText()
      for (const mark of ['Confirmed in code', 'Not found in code', 'Found, not declared']) assert(words.includes(mark), mark)
      assert.equal(await page.locator('.delivery-review h3 .yolo').innerText(), 'YOLO')
      await section.scrollIntoViewIfNeeded()
      await shot(page, 'yolo-liberties-' + lower)
    }
    await page.close()
  }
  assert.deepEqual(issues, [])
  console.log('✓ The YOLO toggle, the card mark and the Liberties taken section render in light and dark')
} finally {
  await browser.close()
}
