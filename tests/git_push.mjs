// Driven by integration.py --git-push: the Git handoff panel's Open pull request.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, run, phase, line } = JSON.parse(payload)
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
const dialog = page.getByRole('dialog', { name: 'Git handoff' })
const openPR = dialog.getByRole('button', { name: 'Open pull request', exact: true })
async function fits() {
  const overflow = await page.locator('body, dialog, dialog .body, .pull')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
}
try {
  await page.goto(origin + '/?project=' + project + '&review=' + run)
  await page.getByRole('button', { name: 'Git handoff', exact: true }).click()
  await dialog.getByRole('link', { name: 'Download bundle' }).waitFor()
  assert.equal(await dialog.getByRole('button', { name: 'Pull request', exact: true }).getAttribute('aria-pressed'), 'true')
  await dialog.getByText('Other ways').waitFor()
  if (phase === 'blocked') {
    await dialog.getByRole('status').filter({ hasText: line }).waitFor()
    assert.equal(await openPR.count(), 0)
    console.log('✓ The panel says in one line why it cannot open a PR and keeps the bundle.')
  } else {
    await dialog.getByText(/^Pushes the approved tree to a new branch on example\/calculator/).waitFor()
    await page.setViewportSize({ width: 390, height: 844 })
    await fits()
    await openPR.click()
    const link = dialog.getByRole('link', { name: /^PR #\d+$/ })
    await link.waitFor({ timeout: 60000 })
    assert.match(await link.getAttribute('href'), /^https:\/\/github\.com\/example\/calculator\/pull\/\d+$/)
    await dialog.getByText('Pull request open').waitFor()
    await dialog.getByText(/· Draft ·/).waitFor()
    await dialog.getByText(/^sf\/b[0-9a-f]{8}-/).waitFor()
    assert.equal(await openPR.count(), 0)
    await fits()
    console.log('✓ Open pull request pushes, then shows the draft PR link and branch in the panel.')
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
