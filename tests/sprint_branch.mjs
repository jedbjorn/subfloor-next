// Driven by integration.py --sprint-branch: a sprint with one branch and one
// pull request on the board and in its review. Light, dark and phone, with
// screenshots when SF_SCREENSHOTS is set.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, run, name } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const issues = []
// What each view has to say, on the board and in the review.
const words = {
  verifying: { board: ['Verifying', 'Unit 3'], review: ['Verifying'] },
  concluded: { board: ['Sprint concluded'], review: ['Used the finished work.', 'Seen working'] },
  failing: { board: ['Nothing is merged. Keep repairing or stop?'], review: ['The note is missing when the app is opened.', 'Failed'] },
  waits: { board: ['Ready to merge', 'Waits for you to merge', 'Merge when ready'], review: ['Merge when ready', 'Seen working'] },
  overlaps: { board: ['Ready to merge', 'waits for you to merge it', 'Merge when ready'], review: ['waits for you to merge it', 'Waits for you', 'Merge when ready'] },
  stuck: { board: ['Question for you', 'Go on without it'], review: ['Go on without it'] },
}[name]
try {
  for (const [theme, width, height, suffix] of [['Light', 1400, 1000, ''], ['Dark', 1400, 1000, ''], ['Light', 390, 844, '-phone']]) {
    const page = await browser.newPage({ viewport: { width, height } })
    page.setDefaultTimeout(10000)
    page.on('pageerror', e => issues.push(e.message))
    await page.route('**/*', route => {
      if (new URL(route.request().url()).origin === origin) return route.continue()
      issues.push(route.request().url())
      return route.abort()
    })
    assert((await page.request.post(origin + '/api/preferences', { data: { theme } })).ok())
    for (const [part, at] of [['board', '&tab=sprints'], ['review', '&review=' + run]]) {
      await page.goto(origin + '/?project=' + project + at)
      await page.locator('[data-theme=' + theme + ']').first().waitFor()
      // A status in a row is a mark with its words as the accessible name.
      for (const text of words[part]) await page.getByText(text).or(page.getByLabel(text)).first().waitFor({ state: 'attached' }).catch(async e => {
        if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/missing.png` })
        throw new Error(`${name} ${part} does not say “${text}”: ${e.message}`)
      })
      if (part === 'board' && (name === 'waits' || name === 'overlaps')) {
        // It stands where the person looks for it, with one button, and the header counts it as Check in does.
        const card = page.locator('.board section').filter({ has: page.getByRole('heading', { name: /^Needs attention/ }) }).locator('.assignment').filter({ hasText: 'Waits for you to merge' })
          .or(page.locator('.board .assignment').filter({ hasText: 'waits for you to merge it' }))
        await card.getByRole('button', { name: 'Merge when ready' }).waitFor()
        assert.equal(await card.getByRole('button', { name: 'Allow merges' }).count(), 0)
        const state = await (await page.request.get(origin + '/api/state?project=' + project)).json()
        const waiting = await (await page.request.get(origin + '/api/check-in')).json()
        assert(waiting.merges.length)
        assert.equal(state.questions, waiting.totals.questions + waiting.merges.length)
      }
      if (part === 'review' && name !== 'verifying' && name !== 'stuck')
        await page.locator('.verified').first().scrollIntoViewIfNeeded()
      const wide = await page.locator('.unit-runs li, .assignment, .verified li').evaluateAll(rows =>
        rows.filter(el => el.getBoundingClientRect().right > innerWidth + 1).map(el => el.className))
      assert.deepEqual(wide, [], part + theme + suffix)
      if (process.env.SF_SCREENSHOTS)
        await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/sprint-${name}-${part}-${theme.toLowerCase()}${suffix}.png`, animations: 'disabled' })
    }
    if ((name === 'waits' || name === 'overlaps') && width > 860) {
      const { sprints } = await (await page.request.get(origin + '/api/state?project=' + project)).json()
      await page.goto(origin + '/?project=' + project + '&conversation=' + sprints.find(s => s.id === run).conversation_id)
      await page.locator('.item[aria-current=true]').getByLabel('Ready to merge').waitFor()
      await page.getByRole('log').getByText(name === 'waits' ? /Waits for you to merge #\d+/ : /#\d+ waits for you to merge it: /).waitFor()
      if (process.env.SF_SCREENSHOTS)
        await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/sprint-${name}-chat-${theme.toLowerCase()}.png`, animations: 'disabled' })
    }
    if (name === 'concluded') {
      await page.goto(origin + '/api/runs/' + run + '/report')
      for (const text of ['Seen working', 'Unit 3']) await page.getByText(text).first().waitFor()
      if (process.env.SF_SCREENSHOTS)
        await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/sprint-report-${theme.toLowerCase()}${suffix}.png`, fullPage: true })
    }
    await page.close()
  }
} finally {
  await browser.close()
}
assert.deepEqual(issues, [])
console.log('  ✓ Looked at: ' + name)
