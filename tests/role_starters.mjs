// The New chat cards of each role, in a browser. Run by integration.py --role-starters.
import { strict as assert } from 'node:assert'
import { collaborator } from './sharing.mjs'

const expected = {
  DEV: ['Quick fix', 'Ask a question'],
  PLN: ['Mini-sprint', 'Explore an idea', 'Follow-up spec', 'Big feature', 'Ask a question'],
  REV: ['Investigate a problem', 'Ask a question'],
  ADM: ['Add a machine', 'Set up this project', 'Admin work', 'Ask a question'],
}

export async function roleStarters(page, browser, url, data, shot) {
  const { say } = data
  const composer = page.getByLabel('Message', { exact: true })
  const group = (on = page) => on.getByRole('group', { name: 'Start with' })
  const card = (name, on) => group(on).getByRole('button', { name, exact: true })
  const pressed = on => group(on).getByRole('button', { pressed: true }).allInnerTexts()
  const send = page.getByRole('button', { name: 'Send message' })
  const mode = name => page.getByRole('group', { name: 'Chat mode' }).getByRole('button', { name })
  const workload = page.getByLabel('Workload', { exact: true })
  const log = page.getByRole('log', { name: 'Conversation' })
  const form = page.getByRole('dialog', { name: 'Start mini-sprint' })
  const state = async project => (await (await page.request.get(url + '/api/state?project=' + (project ?? data.project))).json())
  const launched = async () => { const s = await state(); return s.mini_sprints.length }
  const posts = []
  page.on('request', r => { if (r.method() === 'POST' && r.url().endsWith('/runs')) posts.push(r.postDataJSON()) })
  const names = async (on = page) => (await group(on).getByRole('button').evaluateAll(all => all.map(b => b.getAttribute('aria-label'))))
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
        await page.waitForTimeout(300)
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
    assert.deepEqual(await names(), expected[role])
  }
  const guest = await collaborator(browser, data.path, data.user)
  try {
    await guest.goto('https://subfloor.example.ts.net/?project=' + data.project + '&draft=ADM')
    await group(guest).waitFor()
    assert.deepEqual(await names(guest), ['Ask a question'], 'ADM\'s tasks are a project admin\'s')
    await guest.goto('https://subfloor.example.ts.net/?project=' + data.project + '&draft=REV')
    await group(guest).waitFor()
    assert.deepEqual(await names(guest), expected.REV)
  } finally { await guest.close() }
  console.log('✓ Each role shows its own cards in both themes, on a phone and at 320 px; Solo and a member see what is theirs')

  // ---- A card sets the mode and the preset. Both stay the person's to change.
  await page.goto(url + '/?project=' + data.project + '&draft=DEV')
  await card('Quick fix').click()
  assert.equal(await workload.inputValue(), 'quick')
  assert.equal(await mode('Build').getAttribute('aria-pressed'), 'true')
  assert(await send.isDisabled(), 'a quick fix needs to know what to fix')
  await workload.selectOption('big')
  assert.match((await pressed()).join(), /^Quick fix/, 'another model is the same task')
  await mode('Ask').click()
  assert.deepEqual(await pressed(), [], 'the mode switch is the person\'s own')
  // Words typed first stay with the card chosen after them.
  await composer.fill('Round the totals.')
  await card('Quick fix').click()
  assert.equal(await composer.inputValue(), 'Round the totals.')
  assert.equal(await mode('Build').getAttribute('aria-pressed'), 'true')
  assert(await send.isEnabled())
  await composer.fill('')
  await page.goto(url + '/?project=' + data.project + '&draft=PLN')
  await card('Mini-sprint').click()
  assert.match((await pressed()).join(), /^Mini-sprint/)
  assert.equal((await pressed()).length, 1)
  assert.equal(await workload.inputValue(), 'medium')
  assert(await send.isEnabled())
  await card('Mini-sprint').click()
  assert.deepEqual(await pressed(), [], 'choosing a card again takes it back')
  assert(await send.isDisabled())
  assert.deepEqual(posts, [], 'no card sends anything')
  console.log('✓ A card sets mode and preset, stays changeable, can be taken back and sends nothing by itself')

  // ---- By keyboard, without a word: the role begins the task.
  await card('Mini-sprint').focus()
  await page.keyboard.press('Enter')
  assert.match((await pressed()).join(), /^Mini-sprint/)
  assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')), 'Message')
  assert.equal(await composer.inputValue(), '')
  assert.deepEqual(posts, [])
  await page.waitForTimeout(300)
  await shot('mini-sprint-chosen')
  await page.keyboard.press('Enter')
  await log.getByText('What should it do?').waitFor({ timeout: 20000 })
  assert.equal(posts.length, 1)
  assert.equal(posts[0].starter, 'mini-sprint')
  assert.equal(posts[0].prompt, say.opening)
  assert.equal(posts[0].kind, 'ask')

  // ---- The spec is settled in chat, then the form opens with it. Only Start launches.
  await composer.fill(say.goal)
  await composer.press('Enter')
  await log.getByText('Is half up right?').waitFor({ timeout: 20000 })
  assert(!posts[1].starter && posts[1].conversation_id)
  await composer.fill(say.agreed)
  await composer.press('Enter')
  await form.waitFor({ timeout: 20000 })
  assert.equal(await form.getByLabel('Scope').inputValue(), data.spec)
  assert.equal(await form.getByLabel('Acceptance criteria').inputValue(), '2.005 + 1 shows 3.01.')
  assert.equal(await launched(), 0)
  await page.waitForTimeout(600)
  await shot('mini-sprint-form')
  await page.keyboard.press('Escape')
  await form.waitFor({ state: 'hidden' })
  assert.equal(await launched(), 0, 'a dismissed form starts nothing')
  assert.equal(posts.length, 3)
  await page.getByRole('group', { name: 'Proposed launch' }).getByRole('button', { name: 'Open' }).click()
  await form.getByRole('button', { name: 'Start mini-sprint' }).click()
  await form.waitFor({ state: 'hidden' })
  await page.getByRole('group', { name: 'Started from this reply' }).waitFor()
  assert.equal(await launched(), 1)
  const built = async () => (await state()).mini_sprints[0]
  assert.notEqual((await built()).conversation_id, new URL(page.url()).searchParams.get('conversation'), 'DEV builds in its own chat')
  for (let i = 0; (await built()).status !== 'verified' && i < 300; i++) await page.waitForTimeout(300)
  assert.equal((await built()).delivery.stage, 'concluded')
  await composer.fill(say.after)
  await composer.press('Enter')
  await log.getByText('It rounds to cents').waitFor({ timeout: 20000 })
  assert.equal(await launched(), 1)
  console.log('✓ Card, talk, spec, form, Start: one reviewed mini-sprint, and nothing before the person started it')
}
