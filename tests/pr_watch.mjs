// Driven by integration.py --pr-watch: the Git handoff panel's PR watch state
// and the run page's chip, in one theme, with a screenshot of each.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, run, name, theme } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const page = await browser.newPage({ viewport: { width: 1180, height: 860 } })
page.setDefaultTimeout(7500)
const issues = []
page.on('pageerror', e => issues.push(e.message))
await page.route('**/*', route => {
  if (new URL(route.request().url()).origin === origin) return route.continue()
  issues.push(route.request().url())
  return route.abort()
})
// What the panel says, the state of its mark, and the run page chip.
const expected = {
  pending: [/^Checks running · 9 of 12$/, 'working', /^PR #\d+ · CI 9\/12$/],
  red: [/^Checks failed · Lint, Tests$/, 'failed', /^PR #\d+ · CI failed$/],
  green: [/^Checks passed$/, 'done', /^PR #\d+ · CI passed$/],
  none: [/^No checks on this PR$/, null, /^PR #\d+ · No CI$/],
  unreachable: [/^GitHub unreachable since .+ · Retrying$/, 'offline', /^PR #\d+ · GitHub unreachable$/],
  'access-lost': [/^GitHub access lost · Check Settings → GitHub, then Check now$/, 'you', /^PR #\d+ · GitHub access lost$/],
  merged: [/Pull request merged/, 'done', /^PR #\d+ · Merged$/],
}[name]
async function shot(target, file) {
  if (process.env.SF_SCREENSHOTS) {
    await target.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + file + '.png', animations: 'disabled' })
  }
}
try {
  assert((await page.request.post(origin + '/api/preferences', { data: { theme } })).ok())
  await page.goto(origin + '/?project=' + project + '&review=' + run)
  await page.locator('[data-theme=' + theme + ']').first().waitFor()
  const chip = page.locator('.pr-chip').first()
  await chip.waitFor()
  assert.match((await chip.innerText()).trim(), expected[2])
  await page.getByRole('button', { name: 'Git handoff', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'Git handoff' })
  const words = dialog.getByText(expected[0])
  await words.first().waitFor()
  if (expected[1]) {
    const mark = name === 'merged' ? dialog.locator('h3 [data-status]').first()
      : dialog.locator('.watch [data-status]').filter({ hasText: new RegExp(expected[0].source.replace(/^\^|\$$/g, '')) }).first()
    assert.equal(await mark.getAttribute('data-status'), expected[1])
  }
  // Waiting on GitHub is never red.
  if (name === 'unreachable' || name === 'access-lost' || name === 'pending') {
    assert.equal(await dialog.locator('.watch [data-status=failed], .watch [data-status=blocked]').count(), 0)
  }
  if (name !== 'merged') {
    await dialog.getByText(/^Checked \d/).waitFor()
    await dialog.getByRole('button', { name: 'Check now' }).waitFor()
  }
  const overflow = await page.locator('dialog, .pull, .watch')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  await shot(dialog, 'pr-watch-' + name + '-' + theme.toLowerCase())
  if (name === 'pending') {
    await page.getByRole('button', { name: 'Close' }).first().click()
    await shot(page, 'pr-watch-run-page-' + theme.toLowerCase())
  }
  assert.deepEqual(issues, [])
  console.log('✓ ' + theme + ' · ' + name)
} finally {
  await browser.close()
}
