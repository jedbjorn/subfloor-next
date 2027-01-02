// What was recorded shows under the reply as a line that opens, on Decisions and on the card of
// its stream, in force and its owner's to change. Nothing waits for an approval.
import { strict as assert } from 'node:assert'
import { launch } from './page.mjs'

const [port, json] = process.argv.slice(2)
const ids = JSON.parse(json)
const { project, conversation, mine, member, pref } = ids
const local = 'http://127.0.0.1:' + port
const at = query => local + '/?project=' + project + query
const browser = await launch()
const page = await browser.newPage({ reducedMotion: 'reduce' })
page.setDefaultTimeout(10000)
const issues = []
page.on('pageerror', e => issues.push(e.message))
const chat = at('&tab=chats&conversation=' + conversation)
const first = 'Never notify guests by text message.', habit = 'Use short summaries.'
const said = 'Guests get no texts. Keep answers short.'
const held = 'The portal must work without network access.'
// Nothing asks for an approval or an opinion any more.
const gone = on => on.getByRole('button', { name: /^(Approve|Reject|Defer|Useful|Not useful)$/ })
const get = async path => (await page.request.get(local + '/api/' + path)).json()
const state = () => get('state?project=' + project)
const plan = await get('projects/' + project + '/plan')
const stream = id => { const s = plan.streams.find(s => s.id === id); return 'Stream #' + s.number + ' · ' + s.name }
const billing = stream(ids.billing), reports = stream(ids.reports)
const related = 'Holds for ' + reports + ' as well: “' + held + '”'

async function shot(name, on = page) {
  const width = await on.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
  assert(width <= 0, name + ' scrolls sideways by ' + width)
  const text = await on.locator('body').innerText()
  // A teammate's preference and what a teammate said are never shown to anyone else.
  assert(!ids.private.some(word => text.includes(word)), name + ' shows what belongs to a teammate')
  assert.equal(await gone(on).count(), 0, name + ' offers an approval')
  if (process.env.SF_SCREENSHOTS) await on.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
}
const line = (on, name) => on.getByRole('button', { name, exact: true })
const entry = on => on.getByRole('group', { name: 'Recorded entry' })
const field = scope => scope.getByRole('textbox', { name: 'Line', exact: true })
// Where it holds, as the opened entry says it.
const where = (scope, text) => scope.locator('.where').getByText(text, { exact: true })
const place = scope => scope.getByLabel('Kind and place')
const record = (on, id) => on.locator('#decision-' + id)
// The group of one stream or place inside a part of Decisions.
const part = (on, name) => on.getByRole('region', { name, exact: true })
const group = (scope, name) => scope.getByRole('group', { name, exact: true })

try {
  for (const [theme, width] of [['Light', 1280], ['Dark', 360]]) {
    await page.setViewportSize({ width, height: 840 })
    assert((await page.request.post(local + '/api/preferences', { data: { theme } })).ok())
    await page.goto(chat)
    // The right name of the three, and closed they show no text.
    for (const name of ['Decision recorded', 'Project preference recorded', 'Global preference recorded']) {
      assert.equal(await line(page, name).first().getAttribute('aria-expanded'), 'false', name)
    }
    assert.equal(await line(page, 'Decision recorded').count(), 2)
    const log = page.getByRole('log', { name: 'Conversation' })
    assert.equal(await line(page, 'Decision updated').getAttribute('aria-expanded'), 'false')
    for (const text of [first, habit, 'Write dates as day, month, year.', held]) assert.equal(await log.getByText(text).count(), 0, text)
    assert.equal(await page.getByRole('group', { name: 'Proposed decision' }).count(), 0)
    await shot('decision-chat-' + theme)
    // Opened in place: the current line, where it holds and what the person said.
    await line(page, 'Decision recorded').first().click()
    const opened = entry(page)
    await where(opened, 'Whole project').waitFor()
    assert.equal(await field(opened).inputValue(), first)
    await opened.getByText('What you said', { exact: true }).waitFor()
    await opened.getByText(said).waitFor()
    assert.equal(await place(opened).inputValue(), 'project')
    assert.equal(await opened.getByRole('button', { name: 'Retire', exact: true }).count(), 0)
    assert(await opened.getByRole('button', { name: 'Save', exact: true }).isDisabled())
    await line(page, 'Project preference recorded').click()
    await where(entry(page).nth(1), 'Preference · this project').waitFor()
    assert.equal(await field(entry(page).nth(1)).inputValue(), habit)
    await line(page, 'Global preference recorded').click()
    await where(entry(page).nth(2), 'Preference · all my projects').waitFor()
    await shot('decision-chat-opened-' + theme)
    await page.getByRole('button', { name: 'Check in', exact: true }).click()
    const panel = page.getByRole('dialog', { name: 'Check in' })
    await panel.waitFor()
    for (const text of [first, habit]) assert.equal(await panel.getByText(text).count(), 0)
    await page.keyboard.press('Escape')

    await page.goto(at('&tab=decisions'))
    await record(page, mine).waitFor()
    // The person's own, by whole project and by stream, and their preferences by place.
    const own = part(page, 'My decisions')
    await group(own, 'Whole project').locator('#decision-' + mine).waitFor()
    await group(own, billing).locator('#decision-' + ids.scoped).waitFor()
    await record(page, ids.scoped).getByText(/^from Feature #\d+ · Payment portal$/).waitFor()
    const personal = part(page, 'My preferences')
    await group(personal, 'This project').locator('#preference-' + pref).waitFor()
    await group(personal, 'All my projects').locator('#preference-' + ids.everywhere).waitFor()
    // A teammate's decision: the line and the name, read-only, without what they said.
    const theirs = part(page, 'Teammates’ decisions').locator('#decision-' + member)
    await theirs.getByText(ids.user, { exact: true }).waitFor()
    assert.equal(await theirs.getByRole('button').count(), 0)
    assert.equal(await record(page, mine).getByText(ids.user, { exact: true }).count(), 0)
    // How the engine read it shows in place of Active.
    await record(page, ids.once).getByText('One case', { exact: true }).waitFor()
    assert.equal(await record(page, ids.once).getByText('Active', { exact: true }).count(), 0)
    // A long record is in force as it is: it waits to be distilled, or was left as it is with the reason.
    await record(page, ids.waits).getByText('Long, not distilled yet', { exact: true }).waitFor()
    assert.equal(await record(page, ids.waits).getByRole('button', { name: 'Try again', exact: true }).count(), 0)
    if (width === 1280) {
      const rests = record(page, ids.rests)
      await rests.getByText('Left as it is', { exact: true }).waitFor()
      await rests.getByText('It needs more lines than one pass writes', { exact: true }).waitFor()
      await rests.getByRole('button', { name: 'Try again', exact: true }).click()
      await rests.getByText('Long, not distilled yet', { exact: true }).waitFor()
    }
    await page.getByRole('heading', { name: 'Recent changes', exact: true }).waitFor()
    await page.getByRole('group', { name: 'Recent changes' }).getByText(related, { exact: true }).waitFor()
    // The counts of the person's own log, and how many long records wait.
    const going = part(page, 'How it is going')
    await going.getByText('Long records that wait to be distilled', { exact: true }).waitFor()
    await going.getByText('Kind or place changed by hand within a day of filing', { exact: true }).waitFor()
    assert.deepEqual(await page.getByLabel('Decision status').locator('option').allTextContents(), ['Current', 'Retired'])
    assert.equal(await page.getByRole('button', { name: /New decision|Review decisions|Filing|Supersede|Revise/ }).count(), 0)
    await shot('decision-review-' + theme)
    await page.getByRole('heading', { name: 'How it is going', exact: true }).scrollIntoViewIfNeeded()
    await shot('decision-going-' + theme)
    await record(page, mine).getByRole('button', { name: 'Open', exact: true }).click()
    await entry(record(page, mine)).getByRole('button', { name: 'Retire', exact: true }).waitFor()
    await shot('decision-review-opened-' + theme)
  }

  // The owner changes the line, the kind and place and the related streams where it is recorded.
  // A second session of the same login shows each change without a reload.
  await page.setViewportSize({ width: 1280, height: 840 })
  const other = await (await browser.newContext({ reducedMotion: 'reduce', viewport: { width: 1280, height: 840 } })).newPage()
  other.setDefaultTimeout(10000)
  other.on('pageerror', e => issues.push(e.message))
  // The page asks for the counts of the log once, without its rows, and not again when
  // the project changes and no entry does.
  const logs = []
  other.on('request', r => { if (r.url().includes('/api/entries/log')) logs.push(r.url()) })
  await other.goto(at('&tab=decisions'))
  await record(other, mine).waitFor()
  await part(other, 'How it is going').getByText('Long records that wait to be distilled', { exact: true }).waitFor()
  await other.waitForLoadState('networkidle')
  const told = other.waitForResponse(r => r.url().includes('/api/state'))
  const elsewhere = await (await page.request.post(local + '/api/projects/' + project + '/features',
    { data: { title: 'Printed statements', status: 'next', stream_id: ids.reports } })).json()
  await told
  await other.waitForLoadState('networkidle')
  assert.equal(logs.length, 1, logs.join(' '))
  assert(new URL(logs[0]).searchParams.get('counts') === 'true', logs[0])
  await page.goto(chat)
  // What the engine did is one closed line. Opened, it names the action with the current text, Edit and Undo.
  await line(page, 'Decision updated').click()
  const changes = page.getByRole('group', { name: 'Engine changes' })
  await changes.getByText(related, { exact: true }).waitFor()
  await changes.getByRole('button', { name: 'Edit', exact: true }).click()
  await where(entry(changes), 'Also holds for ' + reports).waitFor()
  assert.equal(await field(entry(changes)).inputValue(), held)
  await shot('decision-receipt')
  await changes.getByRole('button', { name: 'Edit', exact: true }).click()
  await entry(changes).waitFor({ state: 'detached' })
  await record(other, ids.scoped).getByText('Also holds for ' + reports, { exact: true }).waitFor()
  // Undo is the person's own edit in one click, and the second session shows it.
  await changes.getByRole('button', { name: 'Undo', exact: true }).click()
  await changes.getByText('Undone', { exact: true }).waitFor()
  assert.equal(await changes.getByRole('button', { name: 'Undo', exact: true }).count(), 0)
  await other.getByRole('group', { name: 'Recent changes' }).getByText('Undone', { exact: true }).waitFor()
  await record(other, ids.scoped).getByText('Also holds for ' + reports, { exact: true }).waitFor({ state: 'detached' })
  await part(other, 'How it is going').getByText('Of the engine’s changes, undone, edited or retired by you within a week', { exact: true }).waitFor()
  assert.deepEqual((await state()).decisions.find(d => d.id === ids.scoped).related, [])
  await line(page, 'Decision updated').click()
  await line(page, 'Decision recorded').first().click()
  const opened = entry(page)
  // Saved when the entry is no longer busy and has nothing left to save.
  const saved = async scope => {
    await scope.getByRole('button', { name: 'Save', exact: true }).click()
    await scope.and(scope.page().locator('[aria-busy="false"]')).waitFor()
    assert(await scope.getByRole('button', { name: 'Save', exact: true }).isDisabled())
  }
  const save = () => saved(opened)
  const decisions = async () => (await state()).decisions
  const preferences = async () => (await state()).personal_preferences

  const second = 'Never notify guests by text message or by phone.'
  await field(opened).fill(second)
  await save()
  await other.getByRole('heading', { name: new RegExp('^Decision #\\d+ · ' + second.replace('.', '\\.') + '$') }).waitFor()
  assert.equal(await other.getByText(first, { exact: true }).count(), 0)
  let now = (await decisions()).find(d => d.body === second)
  assert(now.status === 'active' && now.by_hand && now.id !== mine, JSON.stringify(now))
  assert(!(await decisions()).some(d => d.id === mine))

  // To a stream, with a related one, in one save.
  await place(opened).selectOption('stream:' + ids.billing)
  await opened.getByRole('checkbox', { name: reports, exact: true }).check()
  await save()
  await where(opened, 'Also holds for ' + reports).waitFor()
  const placed = group(part(other, 'My decisions'), billing).locator('#decision-' + now.id)
  await placed.getByText('Also holds for ' + reports, { exact: true }).waitFor()
  now = (await decisions()).find(d => d.id === now.id)
  assert.deepEqual([now.stream.id, now.related.map(s => [s.id, s.by])], [ids.billing, [[ids.reports, 'person']]])

  // The card of a feature shows the lists of its stream: its own, and the related ones by their stream.
  const card = other.locator('dialog[open]').last()
  await other.goto(at('&tab=roadmap&feature=' + ids.feature))
  const ours = card.getByRole('region', { name: 'Stream decisions', exact: true })
  await ours.getByRole('button', { name: new RegExp(second.replace('.', '\\.')) }).waitFor()
  await ours.getByRole('button', { name: /The portal must work without network access\./ }).waitFor()
  await card.getByRole('heading', { name: 'Related decisions · 0', exact: true }).waitFor()
  await other.goto(at('&tab=roadmap&feature=' + elsewhere.id))
  await card.getByRole('heading', { name: 'Stream decisions · 0', exact: true }).waitFor()
  const others = card.getByRole('region', { name: 'Related decisions', exact: true })
  await others.getByRole('button', { name: new RegExp(second.replace('.', '\\.')) }).waitFor()
  await others.getByText('from ' + billing, { exact: true }).waitFor()
  await shot('decision-card', other)
  // A card without a stream shows neither list.
  const loose = plan.features.find(f => !f.stream_id)
  await other.goto(at('&tab=roadmap&feature=' + loose.id))
  await card.getByRole('heading', { name: /^Feature #/ }).waitFor()
  assert.equal(await card.getByRole('heading', { name: /^(Stream|Related) decisions/ }).count(), 0)
  await other.goto(at('&tab=decisions'))
  await record(other, now.id).waitFor()

  // The related stream is removed again, and the decision goes to another stream.
  await opened.getByRole('checkbox', { name: reports, exact: true }).uncheck()
  await save()
  await record(other, now.id).getByText('Also holds for ' + reports, { exact: true }).waitFor({ state: 'detached' })
  await place(opened).selectOption('stream:' + ids.reports)
  await save()
  await group(part(other, 'My decisions'), reports).locator('#decision-' + now.id).waitFor()

  // A decision to a global preference is one step. It is in force at once in the new place.
  await place(opened).selectOption('global')
  await save()
  await where(opened, 'Preference · all my projects').waitFor()
  await group(part(other, 'My preferences'), 'All my projects').getByText(second, { exact: true }).waitFor()
  assert(!(await decisions()).some(d => d.body === second))
  assert((await preferences()).some(p => p.body === second && p.global && p.status === 'active'))
  // To this project's preference, and back to a decision for the whole project.
  await place(opened).selectOption('preference')
  await save()
  await group(part(other, 'My preferences'), 'This project').getByText(second, { exact: true }).waitFor()
  await place(opened).selectOption('project')
  await save()
  await where(opened, 'Whole project').waitFor()
  const back = group(part(other, 'My decisions'), 'Whole project').getByRole('article').filter({ hasText: second })
  await back.waitFor()
  now = (await decisions()).find(d => d.body === second)
  assert(now.status === 'active' && now.stream === null && !(await preferences()).some(p => p.body === second))

  // An edit in the second session shows in the first without a reload, in the field too.
  await back.getByRole('button', { name: 'Open', exact: true }).click()
  const third = 'Never notify guests by text message, phone or post.'
  await field(entry(back)).fill(third)
  await entry(back).getByRole('button', { name: 'Save', exact: true }).click()
  await back.waitFor({ state: 'detached' })
  await page.waitForFunction(text => [...document.querySelectorAll('textarea')].some(t => t.value === text), third)
  // Moved in the second session while the person rewords it in the first: both stay.
  const reworded = third.replace('.', ', ever.')
  await field(opened).fill(reworded)
  const held3 = (await decisions()).find(d => d.body === third)
  assert((await page.request.post(local + '/api/entries/' + held3.id,
    { data: { place: 'stream', stream: ids.billing, project } })).ok())
  await opened.getByText('This entry changed elsewhere.').waitFor()
  await save()
  const placed3 = (await decisions()).find(d => d.body === reworded)
  assert.equal(placed3.stream.id, ids.billing)
  await field(opened).fill(third)
  await place(opened).selectOption('project')
  await save()
  assert.equal(await field(opened).inputValue(), third)

  // "It stands" lifts how the engine read an entry.
  const once = record(other, ids.once)
  await once.getByRole('button', { name: 'Open', exact: true }).click()
  await entry(once).getByText('Read as for one case. It changes nothing else.', { exact: true }).waitFor()
  await entry(once).getByRole('button', { name: 'It stands', exact: true }).click()
  await once.getByText('Active', { exact: true }).waitFor()
  assert.equal((await decisions()).find(d => d.id === ids.once).mark, null)

  // Retire: out of force at once, readable under Retired, and the line in chat says so.
  now = (await decisions()).find(d => d.body === third)
  const mineNow = record(other, now.id)
  await mineNow.getByRole('button', { name: 'Open', exact: true }).click()
  await entry(mineNow).getByRole('button', { name: 'Retire', exact: true }).click()
  await other.getByRole('dialog', { name: 'Retire this entry?' }).getByRole('button', { name: 'Retire', exact: true }).click()
  await mineNow.waitFor({ state: 'detached' })
  await opened.getByText('No longer in force', { exact: true }).waitFor()
  assert(!(await decisions()).some(d => d.body === third))
  await opened.getByRole('button', { name: 'See it in Decisions', exact: true }).click()
  await page.getByLabel('Decision status').waitFor()
  assert.equal(await page.getByLabel('Decision status').inputValue(), 'retired')
  const retired = part(page, 'My retired decisions')
  await retired.locator('#decision-' + now.id + '.selected').getByText('Retired by you', { exact: true }).waitFor()
  // Each earlier wording says why it went and what stands for it now.
  const earlier = retired.locator('#decision-' + mine)
  await earlier.getByText('Edited by you', { exact: true }).waitFor()
  await earlier.getByRole('button', { name: /^Decision #\d+ · / }).waitFor()
  assert.equal(await retired.getByRole('button', { name: 'Open', exact: true }).count(), 0)
  const query = page.getByPlaceholder('Search decisions')
  await query.fill('notify guests')
  await page.waitForResponse(response => response.url().includes('/entries?') &&
    new URL(response.url()).searchParams.get('query') === 'notify guests')
  await earlier.waitFor()
  const pendingSearch = Promise.withResolvers()
  await page.route(url => url.pathname.endsWith('/entries') && url.searchParams.get('retired') === 'false',
    async route => { await pendingSearch.promise; await route.continue() }, { times: 1 })
  await page.getByLabel('Decision status').selectOption('')
  await earlier.waitFor({ state: 'detached' })
  assert.equal(await record(page, mine).count(), 0)
  pendingSearch.resolve()
  await query.fill('')
  await page.getByLabel('Decision status').selectOption('retired')
  await retired.waitFor()
  await shot('decision-retired')

  // On Decisions an entry opened from Recent changes leads to the list of what is out of force as well.
  const recent = other.getByRole('group', { name: 'Recent changes' })
  await recent.getByRole('button', { name: 'Edit', exact: true }).click()
  assert.equal(await field(entry(recent)).inputValue(), held)
  const scoped = (await decisions()).find(d => d.id === ids.scoped)
  assert((await page.request.post(local + '/api/entries/' + ids.scoped + '/retire', { data: { revision: scoped.revision } })).ok())
  await entry(recent).getByText('No longer in force', { exact: true }).waitFor()
  await entry(recent).getByRole('button', { name: 'See it in Decisions', exact: true }).click()
  await part(other, 'My retired decisions').locator('#decision-' + ids.scoped + '.selected').waitFor()
  assert.equal(await other.getByLabel('Decision status').inputValue(), 'retired')

  // The one limit, under Global settings, Server, Decisions.
  await page.goto(at('&global=server'))
  await page.getByRole('checkbox', { name: 'Use Jev for decisions and preferences' }).waitFor()
  await page.getByRole('link', { name: 'How Jev works' }).waitFor()
  const slider = page.getByRole('slider', { name: 'Entries in each list' })
  assert.deepEqual([await slider.inputValue(), await slider.getAttribute('min'), await slider.getAttribute('max')], ['20', '5', '50'])
  await page.getByRole('link', { name: 'How the entry limit works' }).waitFor()
  const before = (await decisions()).length
  await slider.fill('10')
  await page.waitForFunction(async () => (await (await fetch('/api/server/decisions')).json()).limit === 10)
  await shot('decision-settings')
  await page.reload()
  await page.getByRole('slider', { name: 'Entries in each list' }).waitFor()
  assert.equal(await page.getByRole('slider', { name: 'Entries in each list' }).inputValue(), '10')
  // Lowering it retired nothing.
  assert.equal((await decisions()).length, before)
  await page.getByRole('slider', { name: 'Entries in each list' }).fill('20')
  await page.waitForFunction(async () => (await (await fetch('/api/server/decisions')).json()).limit === 20)

  assert.deepEqual(issues, [])
  console.log('✓ The three lines under the reply open in place. The owner changes line, kind, place and related streams, '
    + 'each in force at once and shown in a second session without a reload. The card shows both lists, a teammate\'s '
    + 'decision is read-only by name, Retire and the limit work, and nothing asks for an approval.')
} finally {
  await browser.close()
}
