// Run with integration.py --work-labels-ui on synthetic local projects.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { pid, first, second, sprint, docs, flag, current, active, name, feature } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const desktop = { width: 1366, height: 900 }
const page = await browser.newPage({ viewport: desktop, reducedMotion: 'reduce' })
page.setDefaultTimeout(7500)
const issues = []
page.on('pageerror', e => issues.push(e.message))
page.on('dialog', async d => { issues.push('Unexpected dialog'); await d.dismiss() })
await page.route('**/*', route => {
  const target = new URL(route.request().url())
  if (target.origin === origin && target.pathname !== '/trap') return route.continue()
  issues.push('Unexpected network request')
  return route.abort()
})
const query = key => new URL(page.url()).searchParams.get(key)
const go = params => page.goto(origin + '/?project=' + pid + '&' + params)
const button = (name, root = page) => root.getByRole('button', { name, exact: true })
const search = name => page.getByLabel('Search ' + name, { exact: true })
const exact = (element, text) => element.getByText(text, { exact: true }).waitFor()
const dialog = page.getByRole('dialog')
const board = page.locator('.board')
const review = page.locator('.review')
const picker = page.getByLabel('Select run', { exact: true })
const one = 'Mini-sprint #1 · Keep cents in totals'
const two = 'Mini-sprint #2 · Keep cents in totals'
const three = 'Sprint #3 · Add both invoice amounts'
const four = 'Mini-sprint #4 · ' + name
const original = 'Feature #1 · Line totals'
const longScope = 'Feature #2 · ' + feature.title.replace('\u202e', '')

async function capture(label) {
  await page.evaluate(() => document.fonts.ready)
  const overflow = await page.locator('main, .page-body, .pane-bar, .board, .card, .card strong, .threads .item, .review, .picker, .scope, .timeline, .units, .fields, .composer, .messages, dialog .body')
    .evaluateAll(rows => rows.filter(el => el.clientWidth && el.scrollWidth > el.clientWidth + 1)
      .map(el => [el.className || el.tagName, el.scrollWidth, el.clientWidth]))
  assert.deepEqual(overflow, [], label + ' overflow')
  assert.doesNotMatch(await page.locator('body').innerText(), /Other member's private build|Different project/)
  if (process.env.SF_SCREENSHOTS) await page.screenshot({
    path: process.env.SF_SCREENSHOTS + '/work-' + label + '.png', animations: 'disabled',
  })
}

try {
  await go('tab=sprints')
  for (const label of [one, two, three, four, longScope]) await exact(board, label)
  assert.doesNotMatch(await board.innerText(), /Private test notes|Invoice adjustments|REV_HOLD_DEV|\u202e/)
  await capture('board-dark')
  const cards = board.locator('.card')
  for (const [term, count] of [['keep cents', 2], [original, 3], ['#2', 1], ['#3', 1]]) {
    await search('sprints').fill(term)
    assert.equal(await cards.count(), count)
  }
  await cards.press('Enter')
  await picker.waitFor()
  assert.equal(await picker.inputValue(), sprint.id)
  await exact(review, original)
  const spec = 'Spec #' + docs.spec.number + ' · ' + docs.spec.title + ' · revision 1'
  const doc = 'Doc #' + docs.doc.number + ' · ' + docs.doc.title
  const raised = 'Flag #' + flag.number + ' · ' + flag.title + ' · Resolved'
  for (const text of [spec + ' · Frozen', doc, raised]) await button(text, review).waitFor()
  assert.doesNotMatch(await review.innerText(), /Edited guide|Reworded issue|Invoice adjustments/)
  await capture('review-dark')
  const unit = review.getByRole('button', { name: /^#1 · Cover fractional inputs/ })
  assert.match(await unit.innerText(), /After #3 · Restore accurate totals/)
  await unit.click()
  await exact(dialog, 'DEV unit #1 · Cover fractional inputs')
  await exact(dialog, three)
  await button('Close', dialog).click()
  await button(raised, review).click()
  await exact(dialog, 'Flag #' + flag.number + ' · Reworded issue')
  assert.equal(query('flag'), flag.id)
  await page.goBack()
  await button(doc, review).click()
  await page.getByRole('heading', { name: 'Doc #' + docs.doc.number + ' · Edited guide · revision 2' }).waitFor()
  assert.equal(query('doc'), docs.doc.id)
  await page.goBack()
  await button(spec + ' · Frozen', review).click()
  await page.getByRole('heading', { name: spec, exact: true }).waitFor()
  assert.equal(query('doc'), docs.spec.id)
  console.log('✓ Private board search, historical scope, published labels and exact links after renames')

  await go('tab=sprints')
  await button('Timing').click()
  for (const text of [one, two, three]) await exact(dialog, text)
  await capture('timing-dark')
  await dialog.getByText(two, { exact: true }).click()
  await picker.waitFor()
  assert.equal(await picker.inputValue(), second.id)
  assert((await picker.locator('option:checked').innerText()).startsWith(two))
  await picker.selectOption(first.id)
  await page.waitForURL(link => link.searchParams.get('review') === first.id)
  assert((await picker.locator('option:checked').innerText()).startsWith(one))
  await button('Chat').click()
  const transcript = page.getByRole('log')
  await exact(transcript, one)
  await exact(page.locator('.chatbar'), two)
  await exact(transcript.locator('.user').first(), original)
  await exact(page.locator('.feature'), 'Feature #1 · ' + current.title)
  assert.equal(await transcript.locator('.prompt').first().innerText(), 'Keep cents in totals\nPrivate test notes')
  await search('chats').fill('#2')
  await exact(page.locator('.threads'), two)
  assert.equal(await page.locator('.threads .item').count(), 1)
  await search('chats').fill('')
  await button('Ask another role', transcript).first().click()
  await exact(dialog, one)
  await exact(dialog, original)
  await button('Cancel', dialog).click()
  await button('Check in').click()
  await exact(dialog, four)
  await exact(dialog, longScope)
  await capture('check-in-dark')
  await button('Close', dialog).click()
  console.log('✓ Same-chat assignment history, exact raw prompt, handoff, timing and cross-project Check in')

  assert((await page.request.post(origin + '/api/preferences', { data: { theme: 'Light' } })).ok())
  await go('tab=sprints')
  await exact(board, four)
  assert.equal(await page.locator('html').getAttribute('data-theme'), 'Light')
  await capture('board-light')
  await page.setViewportSize({ width: 390, height: 844 })
  await search('sprints').fill('Line totals')
  await search('sprints').blur()
  assert.equal(await cards.count(), 3)
  await capture('390-line-totals-light')
  for (const width of [320, 390]) {
    await page.setViewportSize({ width, height: width === 320 ? 740 : 844 })
    await go('tab=sprints')
    await exact(board, four)
    await capture(width + '-board-light')
    await board.getByText(four, { exact: true }).click()
    await picker.waitFor()
    assert.equal(await picker.inputValue(), active.id)
    await exact(review, longScope)
    await capture(width + '-review-light')
    await button('Chat').click()
    await exact(page.locator('.chatbar'), four)
    await exact(page.locator('.feature'), longScope)
    assert.equal(await transcript.getByText(longScope, { exact: true }).count(), 0)
    await button('Steer agent').waitFor()
    await capture(width + '-chat-light')
    await button('Back to chats').click()
    await search('chats').fill(name)
    await exact(page.locator('.threads'), four)
    assert.equal((await page.locator('.threads').innerText()).split('Q4 "tax"').length, 2)
    await capture(width + '-inbox-light')
  }
  assert.deepEqual(issues, [])
  console.log('✓ 320px and 390px, active steering, Unicode and literal markup with no script, navigation or overflow')
} finally {
  await browser.close()
}
