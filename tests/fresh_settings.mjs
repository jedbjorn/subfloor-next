// integration.py --maintenance-ui, before any project or provider is configured.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const origin = 'http://127.0.0.1:' + process.argv[2]
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const page = await browser.newPage({ viewport: { width: 360, height: 740 }, hasTouch: true })
page.setDefaultTimeout(7500)
const issues = []
page.on('pageerror', e => issues.push(e.message))
page.on('request', r => {
  if (new URL(r.url()).origin !== origin || r.method() === 'POST' || r.url().endsWith('/check')) issues.push(r.url())
})
const button = name => page.getByRole('button', { name, exact: true })
try {
  await page.goto(origin + '/?global=1')
  await page.getByRole('heading', { name: 'Personal preferences' }).waitFor()
  await controls(page)
  await button('VM pool').tap()
  await page.getByText(/No shared test boxes found/).waitFor()
  await page.getByRole('article', { name: 'Local' }).waitFor()
  assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth))
  if (process.env.SF_SCREENSHOTS) await page.screenshot({path: process.env.SF_SCREENSHOTS + '/pool-fresh.png'})
  await button('Dependabot').press('Enter')
  await page.getByRole('heading', { name: 'No projects to configure' }).waitFor()
  await button('Add your first project').press('Enter')
  await page.getByRole('heading', { name: 'Add your first project' }).waitFor()
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
