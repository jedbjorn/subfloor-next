import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'

// The DevOps screen on a fuller server: several chats, machines in each
// state, two projects and things that wait. tests/ops_ui.py seeds it after
// the first pass.
export async function reference(page, url, { project, other }, shot) {
  const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
  const message = page.getByLabel('Message DevOps', { exact: true })
  const log = page.getByRole('log', { name: 'DevOps conversation' })
  const history = page.getByRole('complementary', { name: 'DevOps chat history' })
  const panel = page.getByRole('complementary', { name: 'Reference' })
  const rows = scope => scope.locator('.conversation[data-chat]:not([data-chat=""])')
  const api = async (path, data) => {
    const response = data ? await page.request.post(url + '/api/' + path, { data })
      : await page.request.get(url + '/api/' + path)
    assert(response.ok(), await response.text())
    return response.json()
  }
  const theme = async name => {
    await api('preferences', { theme: name })
    await page.locator('html[data-theme=' + name + ']').waitFor()
  }
  async function size(width, name, height = width > 600 ? 900 : 844) {
    await page.setViewportSize({ width, height })
    await page.evaluate(() => document.fonts.ready)
    const overflow = await page.locator('body, main, .shell > header, .pane-bar, .frame, aside, .scroll, .composer, .box, dialog, dialog .body')
      .evaluateAll(list => list.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => [el.className || el.tagName, el.scrollWidth, el.clientWidth]))
    assert.deepEqual(overflow, [], 'overflow at ' + width)
    if (!name) return
    // A picture shows the screen at rest: nothing under the pointer, each panel from its top.
    await page.mouse.move(0, 0)
    await page.locator('aside, dialog .body').evaluateAll(list => list.forEach(el => { el.scrollTop = 0 }))
    await shot(name)
  }
  const sends = []
  page.on('request', request => {
    if (new URL(request.url()).pathname === '/api/ops/runs') sends.push(request.postDataJSON())
  })
  const status = row => row.locator('[data-status]').getAttribute('data-status')
  // A pressed row is raised at once; its chat has loaded when the draft and the turns are its own.
  const draft = text => page.waitForFunction(text => document.querySelector('[aria-label="Message DevOps"]')?.value === text, text)
  const raised = chat => page.waitForFunction(id => document.querySelector('aside [aria-current=true]')?.dataset.chat === id, chat.id)

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(url + '/?ops=1')
  await message.waitFor()
  await theme('Dark')

  // The chats, newest first, each with when it was last active and where it stands.
  const chats = (await api('ops')).conversations
  assert(chats.length >= 5, 'several chats')
  assert.deepEqual(chats.map(c => c.updated_at), chats.map(c => c.updated_at).sort().reverse())
  await rows(history).nth(chats.length - 1).waitFor()
  assert.deepEqual(await rows(history).evaluateAll(list => list.map(el => el.dataset.chat)), chats.map(c => c.id))
  assert.equal(await history.locator('[aria-current=true]').getAttribute('data-chat'), chats[0].id)
  assert.equal(await rows(history).locator('time').count(), chats.length)
  const asking = chats.find(c => c.open_questions)
  const done = chats.slice(1).find(c => c.status === 'complete' && !c.open_questions)
  const stopped = chats.find(c => c.status === 'cancelled')
  assert(asking && done && stopped, JSON.stringify(chats.map(c => [c.status, c.open_questions])))
  const row = chat => history.locator('.conversation[data-chat="' + chat.id + '"]')
  assert.equal(await status(row(asking)), 'you')
  assert.equal(await status(row(done)), 'done')
  assert.equal(await status(row(stopped)), 'stopped')
  assert.equal(await row(asking).getByRole('img', { name: 'Question for you' }).count(), 1)
  // Pressing a row opens that chat; its draft stays with it.
  await message.fill('A note for the newest chat')
  await row(done).click()
  await raised(done)
  await draft('')
  await log.getByText(done.title).first().waitFor()
  await row(chats[0]).click()
  await raised(chats[0])
  await draft('A note for the newest chat')
  await message.fill('')
  // New chat: an empty chat with its own row, and the list under it unchanged.
  await button('New chat', history).click()
  await page.getByText('What does this server need?').waitFor()
  assert.equal(await history.locator('[aria-current=true]').getAttribute('data-chat'), '')
  assert.equal(await history.locator('[aria-current=true]').innerText().then(text => /^New chat\s*Draft$/.test(text.trim())), true)
  assert(await button('New chat', history).isDisabled())
  assert.equal(await rows(history).count(), chats.length)
  await row(asking).click()
  await page.getByRole('complementary', { name: 'Questions from DevOps, 1 open' }).getByText(/Which operating system/).waitFor()
  await page.getByRole('button', { name: /Fold the questions away$/ }).click()
  assert.equal(await history.locator('[data-chat=""]').count(), 0)
  console.log('✓ DevOps chats newest first with their state, switching with separate drafts, and New chat')

  // What waits: on the owner, then on DevOps.
  const you = panel.getByRole('region', { name: 'Waiting on you' })
  const escalated = you.locator('.list-row').filter({ hasText: 'DevOps · ADM escalated' })
  await escalated.waitFor()
  assert.match(await escalated.innerText(), /Which operating system should the spare VM use\?/)
  assert.equal(await status(escalated), 'you')
  const waitingOps = panel.getByRole('region', { name: 'Waiting on DevOps' })
  const request = waitingOps.locator('.list-row').filter({ hasText: other.name + ' asks for a machine' })
  await request.waitFor()
  assert.match(await request.innerText(), /Windows VM/)
  assert.equal(await status(request), 'waiting')
  // The machines, each with what it is for, what runs there and one status.
  const machines = panel.getByRole('region', { name: 'Machines' })
  const machine = name => machines.locator('[data-machine="' + name + '"]')
  await machine('Runner Two').waitFor()
  const expected = {
    Local: [/server/i, null], Builder: [/dev\s*test box\s*Linux · /i, 'connected'], 'Runner Two': [/dev\s*test box\s*Linux/i, 'connected'],
    'Win Bench': [/dev\s*test box\s*Windows/i, 'offline'], 'Mac Mini': [/dev\s*test box\s*macOS/i, 'waiting'], 'Box One': [/test box\s*Linux/i, 'you'],
    spare: [/test box\s*Linux/i, 'connected'], release: [/prod\s*Linux · Off limits/i, 'connected'],
  }
  // A long list folds: six rows, then the rest on request.
  assert.equal(await machines.locator('[data-machine]').count(), 6)
  await button('2 more', machines).click()
  assert.equal(await machines.locator('[data-machine]').count(), 8)
  for (const [name, [words, state]] of Object.entries(expected)) {
    assert.match(await machine(name).innerText(), words, name)
    if (state) assert.equal(await status(machine(name)), state, name)
  }
  assert.match(await machine('Builder').innerText(), new RegExp(project.name))
  assert.equal(await machine('Mac Mini').getByRole('img').getAttribute('aria-label'), 'Box paused · Online · Paused · Disk swap')
  assert.equal(await machine('Box One').getByRole('img').getAttribute('aria-label'), 'Box needs a look · Reachable · Checked just now')
  // The projects and where each lives.
  const projects = panel.getByRole('region', { name: 'Projects' })
  assert.equal(await projects.locator('.list-row').count(), 2)
  for (const p of [project, other]) {
    const line = projects.locator('[data-project="' + p.name + '"]')
    assert.match(await line.innerText(), new RegExp(p.name + '\\s*' + p.dev + '\\s*…/' + p.path.split('/').slice(-2).join('/'), 'i'))
    assert.equal(await line.getByRole('button').getAttribute('title'), p.path + ' · On ' + p.dev + ' · Put its name in your message')
  }
  assert.equal(await panel.locator('a').count(), 0)
  await button('Show fewer', machines).click()
  await page.mouse.move(700, 500)
  await size(1440, 'devops-several-dark')
  console.log('✓ The reference shows what waits, eight machines in their states and both projects')

  // Tapping fills the message and sends nothing.
  await button('Why is Win Bench offline?', panel).click()
  assert.equal(await message.inputValue(), 'Win Bench is offline. Check it and tell me what to do.')
  assert(await message.evaluate(el => el === document.activeElement && el.selectionStart === el.value.length))
  await message.fill('Move')
  await projects.locator('[data-project="' + other.name + '"] button').click()
  await message.pressSequentially(' to')
  await machine('Runner Two').getByRole('button').click()
  assert.equal(await message.inputValue(), 'Move ' + other.name + ' to Runner Two')
  await message.fill('')
  await request.getByRole('button').click()
  assert.equal(await message.inputValue(), 'Offer a machine for ' + other.name + '’s request.')
  await button('Clean up Box One', panel).click()
  assert.match(await message.inputValue(), /request\.\nTest box Box One has changes left after a run\. Help me clean it up\.$/)
  assert.equal(sends.length, 0)
  assert(!await button('Send message').isDisabled())
  await message.fill('')
  // A waiting row opens its chat.
  await button('New chat', history).click()
  await escalated.getByRole('button').click()
  await page.getByRole('complementary', { name: 'Questions from DevOps, 1 open' }).getByText(/Which operating system/).waitFor()
  await page.getByRole('button', { name: /Fold the questions away$/ }).click()
  assert.equal(await history.locator('[aria-current=true]').getAttribute('data-chat'), asking.id)
  await theme('Light')
  await size(1440, 'devops-several-light')
  await size(1366, 'devops-screen', 850)
  await size(1920, 'devops-several-wide-light', 1080)
  await theme('Dark')
  await size(1920, 'devops-several-wide-dark', 1080)
  console.log('✓ Examples, names and a machine request fill the message unsent, and a waiting row opens its chat')

  // Between a phone and a wide screen the chats stay and the reference opens from the bar.
  await size(1024, 'devops-several-medium-dark', 768)
  assert.equal(await history.count(), 1)
  assert.equal(await panel.count(), 0)
  await button('Reference').click()
  const side = page.getByRole('dialog', { name: 'Reference' })
  await side.locator('[data-machine="Runner Two"]').waitFor()
  await controls(page)
  await size(1024, 'devops-several-medium-reference', 768)
  await page.keyboard.press('Escape')
  await side.waitFor({ state: 'hidden' })

  // A phone: one control shows the chat in view and opens the list.
  await size(390, 'devops-several-phone-dark')
  const control = page.getByRole('button', { name: 'DevOps chats', exact: true })
  assert.equal(await history.count() + await panel.count(), 0)
  assert.equal(await control.getAttribute('data-chat'), asking.id)
  assert.match(await control.innerText(), new RegExp('^' + asking.title.slice(0, 12)))
  await control.click()
  const list = page.getByRole('dialog', { name: 'DevOps chats' })
  await rows(list).nth(chats.length - 1).waitFor()
  assert.deepEqual(await rows(list).evaluateAll(all => all.map(el => el.dataset.chat)), chats.map(c => c.id))
  assert.equal(await list.locator('[aria-current=true]').getAttribute('data-chat'), asking.id)
  await size(390, 'devops-several-phone-chats')
  await button('Close', list).click()
  await list.waitFor({ state: 'hidden' })
  assert.equal(await control.getAttribute('data-chat'), asking.id)
  await control.click()
  await page.keyboard.press('Escape')
  await list.waitFor({ state: 'hidden' })
  await control.click()
  await list.locator('.conversation[data-chat="' + done.id + '"]').click()
  await list.waitFor({ state: 'hidden' })
  await log.getByText(done.title).first().waitFor()
  await page.waitForFunction(id => document.querySelector('[aria-label="DevOps chats"]')?.dataset.chat === id, done.id)
  assert.equal(await control.getAttribute('data-chat'), done.id)
  await control.click()
  await button('New chat', list).click()
  await list.waitFor({ state: 'hidden' })
  await page.getByText('What does this server need?').waitFor()
  assert.equal(await control.getAttribute('data-chat'), '')
  assert.match(await control.innerText(), /^New chat/)
  // The reference on a phone: a drawer that closes when an example is taken.
  await button('Reference').click()
  await side.locator('[data-machine="Box One"]').waitFor()
  await size(390, 'devops-several-phone-reference')
  await button('What is waiting on me?', side).click()
  await side.waitFor({ state: 'hidden' })
  assert.equal(await message.inputValue(), 'What is blocked, and what is waiting on me?')
  assert.equal(sends.length, 0)
  await message.fill('')
  await theme('Light')
  await control.click()
  await size(390, 'devops-several-phone-chats-light')
  await list.locator('.conversation[data-chat="' + asking.id + '"]').click()
  await size(390, 'devops-several-phone-light')
  await size(320)
  await control.click()
  await size(320)
  await size(390, 'devops-chats-phone')
  await page.keyboard.press('Escape')
  await theme('Dark')
  console.log('✓ On a phone the chat list and the reference open and close from their controls')
}
