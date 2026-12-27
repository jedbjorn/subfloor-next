// Driven by integration.py --sprint-branch: a sprint with one branch and one
// pull request on the board and in its review. Light, dark and phone, with
// screenshots when SF_SCREENSHOTS is set.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const data = JSON.parse(payload)
const { project, run, name } = data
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
  if (name === 'titles' || name === 'history') await board()
  else for (const [theme, width, height, suffix] of [['Light', 1400, 1000, ''], ['Dark', 1400, 1000, ''], ['Light', 390, 844, '-phone']]) {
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
      if (part === 'board' && name === 'concluded') {
        const finished = page.locator('.finished[data-work="' + run + '"]')
        await finished.getByLabel('Sprint concluded').waitFor()
        assert.doesNotMatch(await finished.innerText(), /Unverified|Ready to merge/)
        assert.equal(await finished.locator('.elapsed').count(), 1)
      }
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

async function board() {
  const page = await browser.newPage({ viewport: { width: 1400, height: 1000 }, hasTouch: true })
  page.setDefaultTimeout(9000)
  const writes = []
  page.on('pageerror', e => issues.push(e.message))
  page.on('request', req => {
    if (req.method() === 'POST' && /\/(runs|new-chat|merge|merges|hold|history)$/.test(req.url()))
      writes.push(new URL(req.url()).pathname)
  })
  const state = await (await page.request.get(origin + '/api/state?project=' + project)).json()
  const item = id => state.sprints.find(s => s.id === id)
  const card = id => page.locator('.board article[data-work="' + id + '"]')
  const board = origin + '/?project=' + project + '&tab=sprints'
  const finish = id => page.locator('.board .finished[data-work="' + id + '"]')
  const button = (text, scope = page) => scope.getByRole('button', { name: text, exact: true })
  const review = async id => {
    await page.locator('.review').waitFor()
    assert.equal(new URL(page.url()).searchParams.get('review'), id)
    assert.equal(await page.getByLabel('Select run', { exact: true }).inputValue(), id)
  }
  const sizes = [['Light', 1440, 960, 4], ['Dark', 920, 820, 2], ['Light', 390, 844, 1], ['Dark', 320, 740, 1]]
  const layout = async (target, columns) => {
    await target.scrollIntoViewIfNeeded()
    await page.evaluate(() => document.fonts.ready)
    assert.equal(await page.locator('.board').evaluate(el => getComputedStyle(el).gridTemplateColumns.split(' ').length), columns)
    const overflow = await page.locator('body, main, .page-body, .board, .assignment, .unit-runs li, .unit-runs .name > .grow, .finished button')
      .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
    assert.deepEqual(overflow, [])
  }
  await page.route('**/*', async route => {
    const url = new URL(route.request().url())
    if (url.origin !== origin) { issues.push(url.origin); return route.abort() }
    // A verified, reviewed PR can be ready on GitHub while the current dev
    // target still lacks a check. The real merge flow is checked in "waits".
    if (name === 'history' && url.pathname.endsWith('/pull-requests')) {
      const response = await route.fetch()
      const json = await response.json()
      const pr = { number: 913, state: 'open', draft: false, reviewed: true, head_moved: false,
        checks: { state: 'green', total: 1, done: 1, failing: [] }, mergeable: 'clean',
        merge: { grant: null, wait: null, reason: null, merge: null } }
      json.pull_requests[data.complete] = pr
      json.pull_requests[data.passed] = { ...pr, number: 914 }
      return route.fulfill({ response, json })
    }
    return route.continue()
  })
  for (const [theme, width, height, columns] of sizes) {
    await page.setViewportSize({ width, height })
    assert((await page.request.post(origin + '/api/preferences', { data: { theme } })).ok())
    await page.goto(board)
    await page.locator('[data-theme=' + theme + ']').first().waitFor()
    if (name === 'titles') {
      const unit = n => card(run).locator('[data-unit="' + n + '"] .name')
      const linked = unit(1).getByRole('button')
      const pending = unit(3).locator('strong')
      await linked.waitFor()
      await layout(linked, columns)
      const title = await linked.innerText()
      assert.equal(title.slice(9), (await pending.innerText()).slice(9))
      assert.match(title, /Note one \[signed\] invoice amounts and .* through the very last word$/)
      assert.doesNotMatch(title, /https:|example.test/)
      for (const row of [unit(1), unit(3)]) {
        const { wraps, clear, inside } = await row.evaluate(el => {
          const label = el.lastElementChild
          const box = label.getBoundingClientRect()
          return { wraps: box.height > parseFloat(getComputedStyle(label).lineHeight) * 2,
            clear: box.left >= el.firstElementChild.getBoundingClientRect().right,
            inside: box.right <= el.closest('li').getBoundingClientRect().right && label.scrollHeight <= label.clientHeight + 1 }
        })
        assert(wraps && clear && inside)
      }
      if (process.env.SF_SCREENSHOTS)
        await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/board-units-' + width + '.png', animations: 'disabled' })
      if (width === 390) await linked.tap()
      else if (width === 1440) await linked.click()
      else await linked.press('Enter')
      await review(item(run).unit_runs.find(u => u.unit === 1).run)
      continue
    }
    await finish(data.complete).getByText('Ready to merge').waitFor()
    await finish(data.passed).getByText('Ready to merge').waitFor()
    await finish(data.complete).getByText('Unverified', { exact: true }).waitFor()
    await layout(finish(data.complete), columns)
    assert.equal(await finish(data.complete).locator('.elapsed').count(), 0)
    assert.equal(await finish(data.passed).locator('.elapsed').count(), 1)
    assert.equal(await page.locator('.finished footer, .finished [role=progressbar], .finished button button, .finished a').count(), 0)
    assert.match(await finish(data.complete).innerText(), /Inspect unverified result \[saved\]/)
    assert.match(await finish(data.cancelled).innerText(), /Cancelled/)
    assert.equal(await finish(data.old).count(), 1)
    assert((await finish(data.old).innerText()).includes('Replaced by Sprint #' + item(data.new).work_ref.number))
    assert.equal(await card(data.new).count(), 1)
    for (const id of [run, data.failed, data.second]) {
      await button('Move to history', card(id)).waitFor()
      const title = await card(id).locator('strong').first().innerText()
      assert.match(title, /Compare \[signed\] invoice amounts/)
      assert.doesNotMatch(title, /example.test|https:|\]\(/)
    }
    assert.match(await card(run).innerText(), /fresh check on the preserved candidate/)
    assert.doesNotMatch(await card(run).innerText(), /Configure a dev check/)
    if (process.env.SF_SCREENSHOTS)
      await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/board-history-' + width + '.png', animations: 'disabled' })
    if (width === 390) await finish(data.complete).getByRole('button').tap()
    else await finish(data.complete).getByRole('button').press('Enter')
    await review(data.complete)
  }
  assert.deepEqual(writes, [])
  if (name === 'history') {
    await page.setViewportSize({ width: 1440, height: 960 })
    await page.goto(board)
    const counts = () => page.locator('.board section h3 .mono').evaluateAll(nodes => nodes.map(n => Number(n.textContent)))
    const search = page.getByRole('searchbox', { name: 'Search sprints' })
    await card(run).waitFor()
    const before = await counts()
    assert.equal(before.length, 4)
    await search.fill('Compare [signed] invoice amounts')
    assert.equal(await page.locator('.board article').count(), 3)
    await search.fill('#' + item(run).work_ref.number)
    assert.equal(await page.locator('.board article').count(), 1)
    await search.fill('')
    await button('Builds', page.getByRole('group', { name: 'Filter assignments' })).click()
    assert.equal(await card(run).count(), 0)
    await button('All', page.getByRole('group', { name: 'Filter assignments' })).click()
    await button('Move to history', card(run)).press('Enter')
    await finish(run).waitFor()
    await finish(run).locator('button:focus').waitFor()
    assert.deepEqual(await counts(), [before[0], before[1], before[2] - 1, before[3] + 1])
    await page.reload()
    await finish(run).waitFor()
    const numbers = await page.locator('.finished').evaluateAll(rows => rows.map(row => row.dataset.work))
    const times = numbers.map(id => Date.parse(item(id).created_at))
    assert.deepEqual(times, [...times].sort((a,b) => b-a))
    await search.fill('#' + item(run).work_ref.number)
    assert.equal(await page.locator('.board article').count(), 1)
    assert.match(await finish(run).innerText(), /Blocked[\s\S]*Unverified/)
    await finish(run).getByRole('button').press('Enter')
    await review(run)
    await page.reload()
    await review(run)
    await page.getByRole('link', { name: 'Download patch' }).waitFor()
    await page.locator('.review').getByText(/saved change/).waitFor()
    await page.locator('.review').getByText('Original check receipt').waitFor()
    await page.locator('.review').getByText(/A dev check is saved now/).waitFor()
    assert.doesNotMatch(await page.locator('.review').innerText(), /Configure a dev check and retry/)
    await page.getByText('Original message at completion').click()
    assert.match(await page.locator('.review').innerText(), /Configure a dev check and retry/)
    await button('Restore to Needs attention').press('Enter')
    await button('Move to history').waitFor()
    await button('Sprints').click()
    await button('Move to history', card(run)).waitFor()
    assert.deepEqual(await counts(), before)
    await finish(data.old).getByRole('button').click()
    await review(data.old)
    await button('Replaced by Sprint #' + item(data.new).work_ref.number).click()
    await review(data.new)
    assert.deepEqual(writes, ['/api/runs/' + run + '/history', '/api/runs/' + run + '/history'])
  }
  await page.close()
}
