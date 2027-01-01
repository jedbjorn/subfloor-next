// The New chat cards of each role, in a browser. Run by integration.py --role-starters.
import { strict as assert } from 'node:assert'
import { writeFileSync } from 'node:fs'
import { collaborator } from './sharing.mjs'
import { pickPreset, runsOn } from './model_field.mjs'
import { settled, until } from './page.mjs'

const expected = {
  DEV: ['UI fix or bug'],
  PLN: ['Start a spec', 'Start a mini-sprint', 'Start a sprint'],
  REV: ['Data Leak Audit', 'RAM Audit', 'Test Audit'],
  ADM: ['Flag sweep', 'Add a machine', 'Set up this project', 'Admin work'],
}

export async function roleStarters(page, browser, url, data, shot) {
  const { say } = data
  const composer = page.getByLabel('Message', { exact: true })
  const group = (on = page) => on.getByRole('group', { name: 'Quick starts' })
  const card = (name, on) => group(on).getByRole('button').filter({ has: page.getByText(name, { exact: true }) })
  const pressed = on => group(on).getByRole('button', { pressed: true }).locator('b').allInnerTexts()
  const send = page.getByRole('button', { name: 'Send message' })
  const mode = name => page.getByRole('group', { name: 'Chat mode' }).getByRole('button', { name })
  const lead = page.getByRole('button', { name: 'Choose lead model', exact: true })
  const preset = name => runsOn(lead, new RegExp('^' + name + ' · '))
  const log = page.getByRole('log', { name: 'Conversation' })
  const state = async project => (await (await page.request.get(url + '/api/state?project=' + (project ?? data.project))).json())
  const launched = async () => { const s = await state(); return s.mini_sprints.length }
  const posts = []
  page.on('request', r => { if (r.method() === 'POST' && r.url().endsWith('/runs')) posts.push(r.postDataJSON()) })
  const names = async (on = page) => (await group(on).getByRole('button').locator('b').allInnerTexts())
  const theme = async value => {
    assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
  }
  async function looks(name) {
    for (const [width, height, suffix] of [[1366, 850, ''], [390, 844, '-phone'], [320, 568, '-small']]) {
      await page.setViewportSize({ width, height })
      assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth), name + suffix + ' scrolls sideways')
      // Every line is whole, inside its card.
      const cut = await group().getByRole('button').evaluateAll(all =>
        all.filter(b => b.scrollWidth > b.clientWidth + 1 || b.scrollHeight > b.clientHeight + 1).map(b => b.innerText))
      assert.deepEqual(cut, [], name + suffix)
      const [box, last, note] = await Promise.all([group(), group().getByRole('button').last(), page.locator('.preset-note')].map(l => l.boundingBox()))
      assert(last.y + last.height <= box.y + box.height + 1 && box.y + box.height <= note.y + 1, name + suffix + ' overlaps: ' + JSON.stringify([box, last, note]))
      for (const value of ['Light', 'Dark']) {
        await theme(value)
        await settled(page)
        await shot(name + suffix + '-' + value.toLowerCase())
      }
    }
    await page.setViewportSize({ width: 1366, height: 850 })
  }

  // ---- Each role has its own cards, and none is chosen for the person.
  for (const [role, cards] of Object.entries(expected)) {
    await page.goto(url + '/?project=' + data.project + '&draft=' + role)
    await group().waitFor()
    assert.deepEqual(await names(), cards, role)
    assert.deepEqual(await pressed(), [])
    assert(await send.isDisabled(), 'an empty chat without a card sends nothing')
    await looks('cards-' + role.toLowerCase())
  }
  for (const role of ['DEV', 'PLN']) {
    await page.goto(url + '/?project=' + data.solo + '&draft=' + role)
    await group().waitFor()
    assert.deepEqual(await names(), expected[role].filter(name => name !== 'Start a sprint'))
  }
  const guest = await collaborator(browser, data.path, data.user)
  try {
    await guest.goto('https://subfloor.example.ts.net/?project=' + data.project + '&draft=ADM')
    await group(guest).waitFor()
    assert.deepEqual(await names(guest), ['Flag sweep'], 'ADM\'s tasks are a project admin\'s')
    await guest.goto('https://subfloor.example.ts.net/?project=' + data.project + '&draft=REV')
    await group(guest).waitFor()
    assert.deepEqual(await names(guest), expected.REV)
  } finally { await guest.close() }
  console.log('✓ Each role shows its own cards in both themes, on a phone and at 320 px; Solo and a member see what is theirs')

  // ---- ADM's own cards fill the box. They stay the person's to change and send nothing.
  await page.goto(url + '/?project=' + data.project + '&draft=ADM')
  await card('Admin work').click()
  assert.deepEqual(await pressed(), ['Admin work'])
  await preset('Quick fix')
  assert(await send.isEnabled())
  await pickPreset(page, 'big')
  assert.deepEqual(await pressed(), ['Admin work'], 'another model is the same task')
  await card('Add a machine').click()
  await preset('Medium feature')
  await card('Add a machine').click()
  assert.deepEqual(await pressed(), [], 'choosing a card again takes it back')
  assert(await send.isDisabled())
  // Keep the modal open while both the window and the chat column move.
  const questionRoute = '**/api/questions?project=' + data.project
  await page.route(questionRoute, route => route.fulfill({ json: { questions: [{
    id: 'preview-question', number: 1, version: 1, project_id: data.project, role: 'PLN',
    topic: 'Scope', question: 'What belongs in the spec?', options: [], status: 'open',
    list: 1, position: 1, created_ms: Date.now(),
  }] } }))
  await page.setViewportSize({ width: 1280, height: 820 })
  await page.goto(url + '/?project=' + data.project + '&draft=PLN')
  const fold = page.locator('.split-view .out .panel .widget[aria-expanded=true]')
  const unfold = page.locator('.dock .widget')
  await fold.click()
  await card('Start a spec').click()
  const spec = page.getByRole('dialog', { name: 'Start a spec' })
  for (const [width, height] of [[1280, 820], [1920, 1080], [2560, 1440], [720, 480], [1280, 820]]) {
    await page.setViewportSize({ width, height })
    for (const out of [false, true]) {
      // The modal keeps the underlying buttons inert to the user. Trigger the same panel change
      // programmatically, as if a question arrived while the modal was open.
      const toggle = out ? unfold : fold
      if (await toggle.count()) await toggle.evaluate(b => b.click())
      await page.waitForFunction(out => document.querySelector('.split-view').classList.contains('asks') === out, out)
      await spec.evaluate(el => Promise.allSettled([...el.getAnimations(), ...document.querySelector('.split-view').getAnimations({ subtree: true })]
        .filter(anim => anim.effect.getTiming().iterations !== Infinity).map(anim => anim.finished)))
      await page.waitForFunction(() => {
        const rect = document.querySelector('dialog[open]').getBoundingClientRect()
        const anchor = document.querySelector('.intro h2').getBoundingClientRect()
        const half = rect.width / 2
        const x = Math.max(half + 14, Math.min(anchor.left + anchor.width / 2, innerWidth - half - 14))
        const y = Math.max(14, Math.min(anchor.top - 14, innerHeight - rect.height - 14))
        return Math.abs(rect.left + half - x) <= 1 && Math.abs(rect.top - y) <= 1 &&
          rect.left >= 13 && rect.right <= innerWidth - 13 && rect.bottom <= innerHeight - 13
      })
    }
  }
  await page.keyboard.press('Escape')
  await spec.waitFor({ state: 'hidden' })
  await page.unroute(questionRoute)
  await page.setViewportSize({ width: 1366, height: 850 })

  // A dialog closes without a trace.
  await page.goto(url + '/?project=' + data.project + '&draft=PLN')
  await card('Start a mini-sprint').click()
  await page.getByRole('dialog').waitFor()
  await page.keyboard.press('Escape')
  assert.deepEqual(await pressed(), [])
  assert(await send.isDisabled())
  assert.deepEqual(posts, [], 'no card of these sends anything')
  console.log('✓ A card sets preset and task, stays changeable, can be taken back and sends nothing by itself')

  // ---- By keyboard, without a word: the role begins the task.
  await card('Start a mini-sprint').focus()
  await page.keyboard.press('Enter')
  const text = page.getByRole('dialog').getByRole('textbox').first()
  assert(await text.evaluate(el => el === document.activeElement))
  assert.deepEqual(posts, [])
  await settled(page)
  await shot('mini-sprint-chosen')
  await page.keyboard.press('Control+Enter')
  await log.getByText('What should it do?').waitFor({ timeout: 20000 })
  assert.equal(posts.length, 1)
  assert.equal(posts[0].starter, 'mini-sprint')
  assert.equal(posts[0].prompt, '')
  assert.equal(posts[0].kind, 'ask')

  // ---- The spec is settled in chat. The person's go starts it, there and then.
  await composer.fill(say.goal)
  await composer.press('Enter')
  await log.getByText('Is half up right?').waitFor({ timeout: 20000 })
  assert(!posts[1].starter && posts[1].conversation_id)
  assert.equal(await launched(), 0)
  await composer.fill(say.agreed)
  await composer.press('Enter')
  await page.getByRole('group', { name: 'Started from this reply' }).waitFor({ timeout: 20000 })
  assert.equal(await page.locator('dialog[open]').count(), 0)
  await shot('mini-sprint-started')
  assert.equal(posts.length, 3)
  assert.equal(await launched(), 1)
  const built = async () => (await state()).mini_sprints[0]
  assert.notEqual((await built()).conversation_id, new URL(page.url()).searchParams.get('conversation'), 'DEV builds in its own chat')
  await until(async () => (await built()).status === 'verified', 'the build', 90000)
  assert.equal((await built()).delivery.stage, 'concluded')
  await composer.fill(say.after)
  await composer.press('Enter')
  await log.getByText('It rounds to cents').waitFor({ timeout: 20000 })
  assert.equal(await launched(), 1)
  console.log('✓ Card, talk, spec, go: one reviewed mini-sprint, and nothing before the person said so')

  // ---- More than twelve decisions in one list: a clean-up is offered first with PLN, for the fullest.
  const post = async (path, body) => {
    const r = await page.request.post(url + '/api/' + path, { data: body })
    assert(r.ok(), path + ' ' + await r.text())
    return r.json()
  }
  const memory = await post('projects/' + data.project + '/streams', { name: 'Project memory', purpose: 'What a project remembers.' })
  const decide = async (body, stream = memory) => {
    const { id } = await post('projects/' + data.project + '/decisions', { body })
    if (stream) await post('entries/' + id, { revision: 1, place: 'stream', stream: stream.id })
  }
  for (let n = 1; n <= 12; n++) await decide(`Rule ${n} of the memory holds.`)
  await page.goto(url + '/?project=' + data.project + '&draft=PLN')
  await group().waitFor()
  assert.deepEqual(await names(), expected.PLN, 'twelve is no clean-up')
  await decide('Rule 13 of the memory holds.')
  const review = 'Review 13 decisions for Project memory'
  await card(review).waitFor()
  assert.deepEqual(await names(), [review, ...expected.PLN])
  await looks('cards-pln-clean-up')
  await theme('Light')
  const teammate = await collaborator(browser, data.path, data.user)
  try {
    await teammate.goto('https://subfloor.example.ts.net/?project=' + data.project + '&draft=PLN')
    await group(teammate).waitFor()
    assert.deepEqual(await names(teammate), expected.PLN, 'a teammate’s own lists count, nobody else’s')
  } finally { await teammate.close() }

  // One click starts it. What was typed goes along, here for the stand-in that reads the list.
  const uses = calls => writeFileSync(data.codex + '/submit.json', JSON.stringify(calls))
  const answered = async () => JSON.parse((await state()).runs.at(-1).answer.split('\n').at(-1))
  const turned = async text => {
    await until(async () => { const last = (await state()).runs.at(-1); return last?.prompt.includes(text) && last.status === 'complete' }, text, 30000)
    // The page knows it too: until then a message would go to the turn that ended.
    await log.getByText(text).first().waitFor()
    await page.locator('.live-status').waitFor({ state: 'detached' })
    return answered()
  }
  uses([{ kind: 'clean_up', number: memory.number }])
  const sent = posts.length
  await composer.fill('DECIDE_SUBMIT')
  await card(review).click()
  const [[read, list]] = await turned('$decisions-maintenance')
  const { request_id: _, ...begun } = posts[sent]
  assert.deepEqual([posts.length, begun.starter, begun.role, begun.kind, begun.prompt],
    [sent + 1, 'decisions-maintenance', 'PLN', 'ask', `$decisions-maintenance Stream #${memory.number} · Project memory DECIDE_SUBMIT`])
  assert(read && list.includes(`Stream #${memory.number} · Project memory (13)`) && list.includes('written by hand'), list)
  await page.getByRole('heading', { name: `Decisions maintenance · Stream #${memory.number} · Project memory` }).waitFor()
  const named = (...rules) => rules.map(n => {
    const [, number, revision] = list.match(new RegExp(`Decision #(\\d+) · Rule ${n} of the memory holds\\.\\n  revision (\\d+) `))
    return { number: +number, revision: +revision }
  })
  uses([{ action: 'clean_up_decisions', stream: memory.number, changes: [
    { change: 'combine', entries: named(1, 2, 3), body: 'The first three rules hold as one.' },
    { change: 'reword', entries: named(4), body: 'Rule 4 holds for new projects.' },
    { change: 'retire', entries: named(5) },
    { change: 'preference', entries: named(6) },
    { change: 'move', entries: named(7), stream: 0 },
  ] }])
  await composer.fill('Yes, write it. DECIDE_SUBMIT')
  await composer.press('Enter')
  const [[wrote, told]] = await turned('Yes, write it.')
  assert(wrote, told)

  // One line under the reply. Opened, it names each change, and Undo brings the three back.
  const head = page.getByRole('button', { name: 'Decisions cleaned up · 13 → 8', exact: true })
  await head.waitFor()
  assert.equal(await page.getByRole('button', { name: /^Decisions? updated/ }).count(), 0)
  await head.click()
  const changes = page.getByRole('group', { name: 'Clean-up' })
  for (const text of ['Combined “Rule 3 of the memory holds.”, “Rule 2 of the memory holds.” and “Rule 1 of the memory holds.” into “The first three rules hold as one.”',
    'Reworded: “Rule 4 holds for new projects.”. Was: “Rule 4 of the memory holds.”.', 'Retired: “Rule 5 of the memory holds.”',
    'A preference now: “Rule 6 of the memory holds.”', 'Moved to the whole project: “Rule 7 of the memory holds.”'])
    await changes.getByText(text, { exact: true }).waitFor()
  await head.scrollIntoViewIfNeeded()
  for (const [width, suffix] of [[1366, ''], [390, '-phone']]) {
    await page.setViewportSize({ width, height: 850 })
    for (const value of ['Light', 'Dark']) {
      await theme(value)
      await settled(page)
      await shot('clean-up-receipt' + suffix + '-' + value.toLowerCase())
    }
  }
  await theme('Light')
  await page.setViewportSize({ width: 1366, height: 850 })
  const active = async () => (await state()).decisions.filter(d => d.mine && d.status === 'active' && d.stream?.id === memory.id).map(d => d.body)
  assert.equal((await active()).length, 8)
  await changes.getByRole('listitem').filter({ hasText: 'Combined' }).getByRole('button', { name: 'Undo', exact: true }).click()
  await changes.getByText('Undone', { exact: true }).waitFor()
  const back = await active()
  assert(back.length === 10 && [1, 2, 3].every(n => back.includes(`Rule ${n} of the memory holds.`)) && !back.some(body => body.startsWith('The first three')), back.join('\n'))

  // No memory of it: the card goes when no list is long, and comes back for the next one that is.
  await page.goto(url + '/?project=' + data.project + '&draft=PLN')
  await group().waitFor()
  assert.deepEqual(await names(), expected.PLN)
  const whole = (await state()).decisions.filter(d => d.mine && d.status === 'active' && !d.stream).length
  for (let n = whole; n < 13; n++) await decide(`Whole rule ${n} holds.`, null)
  await card('Review 13 decisions for the whole project').click()
  await until(async () => posts.at(-1)?.prompt === '$decisions-maintenance the whole project', 'the click for the whole project')
  await until(async () => (await state()).runs.at(-1)?.status === 'complete', 'its turn', 30000)
  console.log('✓ Past twelve decisions in a list PLN offers a clean-up, one click starts it, and what it wrote is one line with Undo')
}
