// Driven by integration.py --private-details: the admins' words, what was
// replaced and what was refused.
import { strict as assert } from 'node:assert'
import { existsSync, mkdirSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, run, phase } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const page = await browser.newPage({ viewport: { width: 1366, height: 900 } })
page.setDefaultTimeout(7500)
const issues = []
page.on('pageerror', e => issues.push(e.message))
await page.route('**/*', route => {
  if (new URL(route.request().url()).origin === origin) return route.continue()
  issues.push(route.request().url())
  return route.abort()
})
const shots = process.env.SF_SCREENSHOTS
async function shot(name, at) {
  for (const [scheme, width, height] of [['light', 1366, 900], ['dark', 1366, 900], ['light', 390, 844], ['dark', 390, 844]]) {
    await page.evaluate(t => { document.documentElement.dataset.theme = t }, scheme === 'light' ? 'Light' : 'Dark')
    await page.setViewportSize({ width, height })
    await at.scrollIntoViewIfNeeded()
    const overflow = await page.locator('body, dialog, dialog .body, .pull, section.fields, details')
      .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
    assert.deepEqual(overflow, [])
    if (!shots) continue
    mkdirSync(shots, { recursive: true })
    await page.waitForTimeout(250)
    await page.screenshot({ path: `${shots}/${name}-${scheme}${width < 400 ? '-phone' : ''}.png` })
  }
  await page.setViewportSize({ width: 1366, height: 900 })
}
try {
  if (phase === 'words') {
    await page.goto(origin + '/?project=' + project + '&tab=settings&settings=github')
    const part = page.getByRole('region', { name: 'Never post' })
    await part.getByLabel('Word', { exact: true }).fill('temporary')
    await part.getByRole('button', { name: 'Add word' }).click()
    await part.getByText('temporary').waitFor()
    await part.getByLabel('Word', { exact: true }).fill('Project Heron')
    await part.getByLabel('Write instead').fill('the project')
    await part.getByRole('button', { name: 'Add word' }).click()
    await part.getByText('→ the project').waitFor()
    await shot('never-post', part)
    await part.getByRole('button', { name: 'Remove temporary' }).click()
    await part.getByText('temporary').waitFor({ state: 'detached' })
  } else {
    await page.goto(origin + '/?project=' + project + '&review=' + run)
    await page.getByRole('button', { name: 'Git handoff', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: 'Git handoff' })
    if (phase === 'replaced') {
      const line = dialog.getByText(/^\d+ private details replaced$/)
      await line.waitFor()
      assert.equal(await dialog.getByText('docs/notes.md:3').first().isVisible(), false)
      await shot('replaced-closed', line)
      await line.click()
      await dialog.getByText('docs/notes.md:3').first().waitFor()
      await dialog.getByText('Private word · the project').first().waitFor()
      await shot('replaced-open', line)
    } else {
      const line = dialog.getByText('Not sent to GitHub: a private detail found')
      await line.waitFor()
      await dialog.getByText('Email address · example@example.com').waitFor()
      await dialog.getByText('A project admin can allow this.').or(dialog.getByRole('button', { name: 'Allow src/mail.py:1' })).first().waitFor()
      await shot('refused', line)
    }
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
