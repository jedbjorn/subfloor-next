// Driven by integration.py --releases: the one line on the chat page and
// Settings → Releases, in light, dark and on a phone, with screenshots when
// SF_SCREENSHOTS is set. The last view presses `press` on the line.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, name, version, line, buttons, settings, press } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const issues = []
const views = [['Light', 1180, 860, ''], ['Dark', 1180, 860, ''], ['Dark', 390, 844, '-phone'], ['Light', 390, 844, '-phone']]
try {
  for (const [theme, width, height, suffix] of views) {
    const page = await browser.newPage({ viewport: { width, height } })
    page.setDefaultTimeout(7500)
    page.on('pageerror', e => issues.push(e.message))
    await page.route('**/*', route => {
      if (new URL(route.request().url()).origin === origin) return route.continue()
      issues.push(route.request().url())
      return route.abort()
    })
    const shot = async where => {
      const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
      assert(over <= 1, `${name} ${where} ${theme}${suffix} is ${over} px too wide`)
      if (process.env.SF_SCREENSHOTS) {
        await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/release-${name}-${where}-${theme.toLowerCase()}${suffix}.png`, animations: 'disabled' })
      }
    }
    assert((await page.request.post(origin + '/api/preferences', { data: { theme } })).ok())
    await page.goto(origin + '/?project=' + project)
    await page.locator('[data-theme=' + theme + ']').first().waitFor()
    const bar = page.getByRole('group', { name: 'Release', exact: true })
    if (line) {
      await bar.getByText(line).waitFor()
      assert.deepEqual((await bar.getByRole('button').allTextContents()).map(s => s.trim()), ['Release ' + version, ...buttons])
      await shot('line')
      await bar.getByRole('button', { name: 'Release ' + version, exact: true }).click()
    } else {
      await page.goto(origin + '/?project=' + project + '&tab=settings&settings=releases')
    }
    const panel = page.getByRole('region', { name: 'Releases', exact: true })
    for (const text of settings) await page.getByText(text).first().waitFor()
    await panel.getByRole('button', { name: 'Log' }).first().click()
    await panel.locator('pre').getByText('building ').first().waitFor()
    await controls(page)
    await shot('settings')
    if (press && suffix && theme === 'Light') {
      await page.goto(origin + '/?project=' + project)
      await bar.getByRole('button', { name: press }).click()
      await bar.waitFor({ state: 'detached', timeout: 30_000 })
    }
    await page.close()
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
