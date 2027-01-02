// Driven by integration.py --merge: the per-work merge line on the Git
// handoff panel, waiting and merged, in one theme, with a screenshot.
import { strict as assert } from 'node:assert'
import { launch } from './page.mjs'
const [port, payload] = process.argv.slice(2)
const { project, run, name, theme, resume } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const browser = await launch()
const page = await browser.newPage({ viewport: { width: 1180, height: 860 } })
page.setDefaultTimeout(7500)
const issues = []
page.on('pageerror', e => issues.push(e.message))
await page.route('**/*', route => {
  if (new URL(route.request().url()).origin === origin) return route.continue()
  issues.push(route.request().url())
  return route.abort()
})
// The words of the second line, the state of its mark, and the chip beside the PR chip.
const expected = {
  checks_running: [/^Waiting for checks$/, 'waiting', 'Merge when ready'],
  checks_failed: [/^Checks failed · waiting for green$/, 'waiting', 'Merge when ready'],
  approval: [/^Needs your approval on GitHub$/, 'you', 'Approve on GitHub'],
  blocked: [/^Blocked on GitHub · approve it or check its rules$/, 'you', 'Approve on GitHub'],
  github: [/^Waiting for GitHub · Could not read the head commit: GitHub refused this sign-in$/, 'waiting', 'Merge when ready'],
  rule: [/^Blocked by a repository rule · Commits must have verified signatures\.$/, 'waiting', 'Merge when ready'],
  behind: [/^Behind the base branch · waiting for a sync$/, 'waiting', 'Merge when ready'],
  conflicted: [/^Conflicts with the base branch · waiting for a fix$/, 'waiting', 'Merge when ready'],
  head_moved: [/^Head changed since approval · not merging$/, 'warning', 'Head changed'],
  paused: [/^Paused · not merging$/, 'waiting', 'Paused'],
  merged: [/^Merged [0-9a-f]{7}$/, 'done', null],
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
  await page.locator('.pr-chip').first().waitFor()
  if (expected[2]) {
    const chip = page.locator('.merge-chip').first()
    await chip.waitFor()
    assert.equal((await chip.innerText()).trim(), expected[2])
  } else {
    assert.equal(await page.locator('.merge-chip').count(), 0)
  }
  await page.getByRole('button', { name: 'Git handoff', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'Git handoff' })
  const line = dialog.locator('.merge')
  await line.waitFor()
  const facts = (await line.locator('p.facts').innerText()).replace(/\s+/g, ' ').trim()
  assert.match(facts, /^PR #\d+ · (?:(?:Draft|Ready for review) · )?sf\/\S+ · Saved check · (?:CI|No CI) · REV round \d+ · Merge: by you$/, facts)
  const words = line.getByText(expected[0])
  await words.first().waitFor()
  // A sign carries its own glyph text: match the words without anchors.
  const mark = line.locator('[data-status]').filter({ hasText: new RegExp(expected[0].source.replace(/^\^|\$$/g, '')) }).first()
  assert.equal(await mark.getAttribute('data-status'), expected[1])
  if (name === 'merged') {
    const after = (await line.locator('p[role=status]').innerText()).replace(/\s+/g, ' ').trim()
    assert.match(after, /^Merged [0-9a-f]{7} · Checkout updated · Integration ✓$/, after)
    assert.equal(await line.getByRole('button').count(), 0)
  } else {
    // Waiting on GitHub or CI is never red; the waiting line has no failed or blocked mark.
    assert.equal(await line.locator('p[role=status] [data-status=failed], p[role=status] [data-status=blocked]').count(), 0)
    await line.getByRole('button', { name: 'Cancel merge' }).waitFor()
  }
  const overflow = await page.locator('dialog, .merge')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  if (!resume) await shot(dialog, 'merge-' + name.replace('_', '-') + '-' + theme.toLowerCase())
  if (resume) {
    await dialog.getByRole('button', { name: 'Close', exact: true }).click()
    await page.getByRole('button', { name: 'Resume work', exact: true }).waitFor()
    await page.goto(origin + '/?project=' + project + '&tab=sprints')
    const control = page.locator('[data-work="' + run + '"]').getByRole('button', { name: 'Resume work', exact: true })
    await control.click()
    await control.waitFor({ state: 'hidden' })
  }
  if (name === 'approval') {
    await dialog.getByRole('button', { name: 'Close', exact: true }).click()
    await dialog.waitFor({ state: 'hidden' })
    await page.getByRole('button', { name: 'Check in', exact: true }).click()
    const panel = page.getByRole('dialog', { name: 'Check in' })
    await panel.getByText(/PR #\d+ · Needs your approval on GitHub/).first().waitFor()
    assert.equal(await panel.locator('.item.question [data-status=you]').count() > 0, true)
    await shot(panel, 'merge-check-in-' + theme.toLowerCase())
  }
  assert.deepEqual(issues, [])
  console.log('✓ ' + theme + ' · ' + name)
} finally {
  await browser.close()
}
