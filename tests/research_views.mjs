// Run only through integration.py --research-views on the disposable local host.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { launch, until } from './page.mjs'

const [port, json] = process.argv.slice(2)
const { project, conversation, number } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const QUESTION = 'What changed in the latest stable Rust release?'
const TITLE = 'Research #' + number + ' · ' + QUESTION
const HARNESS = 'The research harness stopped with an error.'

const browser = await launch()
const issues = []
const page = await browser.newPage({ viewport: { width: 1280, height: 860 }, reducedMotion: 'reduce' })
page.setDefaultTimeout(7500)
page.on('pageerror', e => issues.push(e.message))
await page.route(/^https?:\/\/(?!127\.0\.0\.1:)/, route => {
  issues.push('outside request ' + route.request().url())
  return route.abort()
})
const button = (root, name) => root.getByRole('button', { name, exact: true })
async function shot(name) {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/research-' + name + '.png', animations: 'disabled' })
}
async function theme(value) {
  const res = await page.request.post(local + '/api/preferences', { data: { theme: value } })
  assert(res.ok())
  await page.reload()
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
async function fits(width) {
  const overflow = await page.locator('body, main, dialog, dialog .body')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [], 'horizontal overflow at ' + width)
}
// Light, dark and phone pictures of what is on screen now; `ready` waits for it again after a reload.
async function looks(name, ready) {
  for (const look of ['Light', 'Dark']) {
    await theme(look)
    await ready()
    await fits(1280)
    await shot(name + '-' + look.toLowerCase())
  }
  await page.setViewportSize({ width: 390, height: 844 })
  await ready()
  await fits(390)
  await shot(name + '-phone')
  await page.setViewportSize({ width: 1280, height: 860 })
  await theme('Light')
}
const log = () => page.getByRole('log', { name: 'Conversation' })
const receipt = n => log().getByRole('group', { name: 'Research #' + n, exact: true })
const report = title => page.getByRole('dialog', { name: title, exact: true })
async function api(path) {
  const res = await page.request.get(local + '/api' + path)
  assert(res.ok(), path)
  return res.json()
}

try {
  // ---- the receipt under the lead's turn ----
  await page.goto(local + '/?project=' + project + '&conversation=' + conversation)
  const done = receipt(number)
  await done.waitFor()
  const text = await done.innerText()
  for (const part of [TITLE, '1 search · 1 page', 'Sol · gpt-6.2-sol · medium', 'Open report'])
    assert(text.includes(part), part + ' in ' + text)
  await done.getByLabel('Complete', { exact: true }).waitFor()
  await looks('receipt', () => done.waitFor())
  console.log('✓ The receipt under the turn shows Research #N, status, counts, the lead and Open report')

  // ---- the report view ----
  await button(done, 'Open report').click()
  let view = report(TITLE)
  await view.getByText('Rust 1.100 is the latest stable release', { exact: false }).waitFor()
  await controls(page)
  const sources = view.getByRole('region', { name: 'Sources' })
  const items = await sources.locator('li').evaluateAll(rows => rows.map(li => [li.value, li.innerText]))
  assert.equal(items.length, 3, JSON.stringify(items))
  assert.deepEqual(items.map(([n, t]) => [n, t.includes('Reported by the model')]), [[1, false], [2, false], [3, true]])
  assert.equal(await view.getByRole('heading', { name: 'Sources' }).count(), 1)
  const rels = await view.locator('a[href^="http"]').evaluateAll(links => links.map(a => a.rel))
  assert(rels.length >= 3 && rels.every(rel => rel.includes('noopener') && rel.includes('noreferrer')), rels.join())
  assert.equal(await view.locator('img').count(), 0)
  const head = await view.locator('.metadata').innerText()
  for (const part of ['1 search · 1 page', 'Sol · gpt-6.2-sol · medium', 'Harness web tools'])
    assert(head.includes(part), part + ' in ' + head)
  await view.locator('.metadata').getByLabel('Complete', { exact: true }).waitFor()
  assert.equal(await button(view, 'Cancel').count(), 0)
  await looks('report', async () => {
    if (!await view.isVisible()) await button(receipt(number), 'Open report').click()
    await view.getByRole('region', { name: 'Sources' }).waitFor()
  })
  if (!await view.isVisible()) await button(receipt(number), 'Open report').click()
  console.log('✓ The report view shows the Markdown, numbered sources with the model-reported one marked, '
    + 'counts, lead and web, safe links and no images')

  // ---- Follow up, then Delete ----
  await view.getByLabel('Follow-up question').fill('Which Rust release came before it?')
  await button(view, 'Follow up').click()
  view = page.getByRole('dialog', { name: / · Which Rust release came before it\?$/ })
  await view.waitFor()
  const follow = (await api('/research')).runs.find(r => r.follow_up_number === number)
  assert(follow, 'follow-up run')
  await view.getByText('Building on earlier research.', { exact: false }).waitFor({ timeout: 30000 })
  await view.getByText('Follows #' + number, { exact: true }).waitFor()
  await button(view, 'Delete research').click()
  await button(view, 'Delete').click()
  await view.waitFor({ state: 'detached' })
  assert(!(await api('/research')).runs.some(r => r.id === follow.id))
  console.log('✓ Follow up starts a run on the earlier one and opens it; Delete removes it')

  // ---- Save to Docs ----
  await button(receipt(number), 'Open report').click()
  view = report(TITLE)
  await button(view, 'Save to Docs').click()
  const editor = page.getByRole('dialog', { name: 'Save to Docs', exact: true })
  await editor.waitFor()
  assert.equal(await editor.getByLabel('Document title').inputValue(), TITLE)
  await editor.getByText('Private source · Research #' + number, { exact: true }).waitFor()
  assert((await editor.getByRole('textbox', { name: 'Markdown', exact: true }).inputValue()).includes('## Sources'))
  await button(editor, 'Save document').click()
  await editor.waitFor({ state: 'detached' })
  console.log('✓ Save to Docs proposes the report with its sources as a project document')

  // ---- the Research page, from the navigation drawer ----
  await page.locator('#workspace-home').click()
  await button(page.getByRole('dialog', { name: 'Navigation' }), 'Research').click()
  await page.getByRole('heading', { level: 1, name: 'Research', exact: true }).waitFor()
  assert.match(page.url(), /[?&]research=1/)
  await page.getByText('Ask a question and get a report with numbered web sources.', { exact: true }).waitFor()
  const list = page.getByRole('region', { name: 'Your research' })
  await button(list.getByRole('article', { name: TITLE }), 'Open report').click()
  for (const [label, tab] of [['Example research note', 'docs'], ['Example research card', 'roadmap']]) {
    const link = report(TITLE).locator('a[href]').filter({ hasText: label })
    await link.waitFor()
    const target = new URL(await link.getAttribute('href'), local)
    assert.equal(target.searchParams.get('tab'), tab)
    assert.equal(target.searchParams.get('project'), project)
  }
  await button(report(TITLE), 'Close').click()
  const ask = page.getByRole('form', { name: 'New research' })
  async function begin(question, context = '') {
    await ask.getByLabel('Question', { exact: true }).fill(question)
    if (context) await ask.getByLabel('Context').fill(context)
    await button(ask, 'Start research').click()
    const row = list.getByRole('article', { name: new RegExp('^Research #\\d+ · ' + question.replace(/[.?*+()]/g, '\\$&') + '$') })
    await row.waitFor()
    return row
  }
  const direct = await begin('Is Rust 1.100 the latest stable release?', 'Calculator project')
  await direct.getByLabel('Complete', { exact: true }).waitFor({ timeout: 30000 })
  assert.equal(await ask.getByLabel('Question', { exact: true }).inputValue(), '')
  const broken = await begin('FAIL_TURN on the page')
  await broken.getByText(HARNESS, { exact: true }).waitFor({ timeout: 30000 })
  const held = await begin('HOLD on the page')
  await held.getByLabel('Researching', { exact: true }).waitFor({ timeout: 15000 })
  await button(held, 'Cancel').click()
  await held.getByLabel('Cancelled', { exact: true }).waitFor({ timeout: 15000 })
  await looks('page', () => list.getByRole('article', { name: TITLE }).waitFor())
  await controls(page)
  await broken.getByRole('button', { name: /^Delete research #/ }).click()
  await broken.waitFor({ state: 'detached' })
  // Open and close from the list.
  await direct.getByRole('button', { name: 'Open report' }).click()
  const opened = page.getByRole('dialog', { name: /^Research #\d+ · Is Rust 1.100/ })
  await opened.getByText('Rust 1.100 is the latest stable release', { exact: false }).waitFor()
  assert.match(page.url(), /[?&]run=\d+/)
  await button(opened, 'Close').click()
  await opened.waitFor({ state: 'detached' })
  assert.doesNotMatch(page.url(), /[?&]run=/)
  console.log('✓ The Research page starts research without a lead, lists it newest first with the fixed '
    + 'failure sentence, and opens, cancels and deletes runs')

  // ---- a running receipt and Check in ----
  const res = await page.request.post(local + '/api/projects/' + project + '/runs',
    { data: { kind: 'ask', prompt: 'RESEARCH_DETACH keep researching' } })
  assert(res.ok())
  const detached = (await res.json()).conversation_id
  const live = await until(async () => {
    const { runs } = await api('/research?active=true')
    return runs.length && runs
  }, 'the detached research')
  assert.equal(live.length, 1, JSON.stringify(live))
  await page.goto(local + '/?project=' + project + '&conversation=' + detached)
  const running = receipt(live[0].number)
  await running.getByLabel('Researching', { exact: true }).waitFor({ timeout: 15000 })
  await looks('receipt-running', () => running.waitFor())
  await button(page, 'Check in').click()
  const drawer = page.getByRole('dialog', { name: 'Check in' })
  const section = drawer.getByRole('region', { name: 'Research' })
  await section.getByText('Research #' + live[0].number + ' · HOLD detached research', { exact: true }).waitFor()
  await shot('check-in')
  await button(section, 'Open').click()
  view = report('Research #' + live[0].number + ' · HOLD detached research')
  await view.getByText('Researching…', { exact: true }).waitFor()
  await button(view, 'Cancel').click()
  await view.getByText('Research cancelled.', { exact: true }).waitFor({ timeout: 15000 })
  await button(view, 'Delete research').waitFor()
  await button(view, 'Close').click()
  console.log('✓ Running research shows live on its receipt and in Check in, and its report view cancels it')

  // ---- the lead picker ----
  await page.goto(local + '/?project=' + project + '&global=1')
  await page.getByRole('group', { name: 'Global settings sections' }).getByRole('button', { name: 'Research', exact: true }).click()
  const picker = page.getByRole('region', { name: 'Research lead', exact: true })
  await picker.waitFor()
  const model = picker.getByLabel('Model', { exact: true })
  const thinking = picker.getByLabel('Thinking', { exact: true })
  assert.equal(await model.inputValue(), '')
  assert.deepEqual(await model.locator('optgroup').evaluateAll(groups => groups.map(g => g.label)),
    ['Claude Code', 'Codex', 'OpenCode'])
  for (const id of ['sonnet', 'haiku', 'sol', 'luna', 'opencode:ollama-cloud/example-kimi:cloud']) {
    assert.equal(await model.locator(`option[value="${id}"]`).evaluate(o => o.disabled), false)
  }
  const flash = model.locator('option[value="flash"]')
  assert(await flash.evaluate(o => o.disabled))
  assert((await flash.textContent()).includes('No DeepSeek Flash model is listed on that key.'))
  const rows = picker.getByRole('list', { name: 'Research leads' })
  assert.equal(await rows.locator('li').count(), 3)
  const sol = await rows.locator('li').nth(1).innerText()
  assert(sol.includes('Sol · gpt-6.2-sol · medium') && sol.includes('In use'), await rows.innerHTML())
  assert((await rows.locator('li').first().innerText()).includes('No DeepSeek Flash model is listed on that key.'))
  assert.equal(await picker.locator('a').count(), 0)
  assert.equal(await thinking.count(), 0)
  await looks('settings', () => page.getByRole('group', { name: 'Global settings sections' })
    .getByRole('button', { name: 'Research', exact: true }).click().then(() => picker.waitFor()))
  await page.getByRole('group', { name: 'Global settings sections' }).getByRole('button', { name: 'Research', exact: true }).click()
  async function pick(field, value) {
    const stored = page.waitForResponse(r => r.url().endsWith('/research/leads') && r.request().method() === 'PUT')
    await field.selectOption(value)
    assert((await stored).ok())
    await field.waitFor()
  }
  await pick(model, 'opencode:ollama-cloud/example-kimi:cloud')
  assert.deepEqual(await thinking.locator('option').allTextContents(), ['Default', 'low', 'medium', 'high'])
  await pick(thinking, 'high')
  await rows.getByText('Example Kimi:cloud · high', { exact: true }).waitFor()
  assert.equal(await rows.locator('li').count(), 1)
  assert.deepEqual((await api('/research/leads')).choice,
    { lead: 'opencode', model: 'ollama-cloud/example-kimi:cloud', effort: 'high' })
  await pick(model, 'sol:gpt-6.1-sol')
  await rows.getByText('Sol · gpt-6.1-sol · high', { exact: true }).waitFor()
  assert.deepEqual((await api('/research/leads')).choice, { lead: 'sol', model: 'gpt-6.1-sol', effort: 'high' })
  await page.reload()
  await page.getByRole('group', { name: 'Global settings sections' }).getByRole('button', { name: 'Research', exact: true }).click()
  assert.equal(await thinking.inputValue(), 'high')
  await pick(model, 'luna')
  await rows.getByText('Luna · gpt-6-luna · medium', { exact: true }).waitFor()
  assert.deepEqual(await thinking.locator('option').allTextContents(), ['Default', 'medium'])
  assert.equal(await thinking.inputValue(), '')
  assert.deepEqual((await api('/research/leads')).choice, { lead: 'luna' })
  await pick(model, 'opencode:ollama-cloud/example-8108')
  await rows.getByText('Example 8108', { exact: true }).waitFor()
  assert.equal(await thinking.count(), 0)
  await pick(model, '')
  await rows.getByText('Sol · gpt-6.2-sol · medium', { exact: true }).waitFor()
  assert.equal(await rows.locator('li').count(), 3)
  assert.equal((await api('/research/leads')).choice, null)
  console.log('✓ Research saves an exact OpenCode model and level, keeps supported levels, and resets incompatible levels')

  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
