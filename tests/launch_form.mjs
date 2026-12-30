// The launch form a role opens, in a browser. Run by integration.py --launch-form-ui.
import { strict as assert } from 'node:assert'
import { writeFileSync } from 'node:fs'

export async function launchForm(page, url, data, shot) {
  const { say, chats } = data
  const composer = page.getByLabel('Message', { exact: true })
  const log = page.getByRole('log', { name: 'Conversation' })
  const form = name => page.getByRole('dialog', { name })
  const card = page.getByRole('group', { name: 'Proposed launch' })
  const started = page.getByRole('group', { name: 'Started from this reply' })
  const any = page.locator('dialog[open]')
  const work = async () => (await (await page.request.get(url + '/api/state?project=' + data.project)).json())
  const launched = async () => { const s = await work(); return s.sprints.length + s.mini_sprints.length }
  const kinds = async dialog => {
    const group = dialog.getByRole('group', { name: 'Kind of work' })
    return await group.count() ? group.getByRole('button').allInnerTexts() : ['Quick fix']
  }
  const focused = () => page.evaluate(() => document.activeElement?.textContent?.trim().replace(/\s+/g, ' '))

  async function theme(value) {
    const res = await page.request.post(url + '/api/preferences', { data: { theme: value } })
    assert(res.ok(), await res.text())
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
  }
  // Every screen in both themes, at the desk and on a phone.
  async function looks(name, dialog) {
    for (const [width, height, suffix] of [[1366, 850, ''], [390, 844, '-phone']]) {
      await page.setViewportSize({ width, height })
      if (dialog) {
        const box = await dialog.boundingBox()
        assert(box.x >= 0 && box.x + box.width <= width + 1 && box.y >= 0 && box.y + box.height <= height + 1,
          name + suffix + ' leaves the screen: ' + JSON.stringify(box))
        const wide = await dialog.locator('form, .seat, .options, .foot').evaluateAll(rows =>
          rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className))
        assert.deepEqual(wide, [], name + suffix + ' scrolls sideways')
        const start = await dialog.locator('button[type=submit]').boundingBox()
        assert(start.y + start.height <= height, name + suffix + ' hides Start')
      } else assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth), name + suffix + ' scrolls sideways')
      for (const value of ['Light', 'Dark']) {
        await theme(value)
        await page.waitForTimeout(350)
        await shot(name + suffix + '-' + value.toLowerCase())
      }
    }
    await page.setViewportSize({ width: 1366, height: 850 })
  }
  async function open(id) {
    await page.goto(url + '/?conversation=' + id)
    await log.locator('.markdown').first().waitFor()
  }
  async function tell(text) {
    await composer.fill(text)
    await composer.press('Enter')
  }

  // ---- Nobody said whether merging deploys: the form asks beside the switch, which is on.
  const deploys = page.getByRole('group', { name: 'Merging', exact: true })
  await page.goto(url + '/?project=' + data.project + '&tab=sprints')
  await page.getByRole('button', { name: 'Start sprint' }).click()
  await deploys.waitFor()
  assert.match(await deploys.innerText(), /^Does merging to the default branch deploy to a server\? Publishing a release or package does not count\.\s*Yes\s*No$/)
  assert(await form('Start sprint').getByRole('checkbox', { name: /Merge when verified/ }).isChecked())
  await looks('merge-question', form('Start sprint'))
  await page.keyboard.press('Escape')

  // ---- Quick fix. The reply lands and the form is there, filled in, Start in focus.
  await page.setViewportSize({ width: 1366, height: 850 })
  await open(chats.quick)
  // The moment the form appears, a stray Enter or click lands on Start. It must start nothing.
  await page.evaluate(() => new MutationObserver((_, watch) => {
    const start = document.querySelector('dialog[open] button[type=submit]')
    if (!start) return
    watch.disconnect()
    start.click()
    start.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    window.strayStart = true
  }).observe(document.body, { childList: true, subtree: true }))
  await tell(say.quick)
  const quick = form('Start quick fix')
  await quick.waitFor()
  await page.waitForFunction(() => window.strayStart)
  assert.equal(await quick.getByLabel('Scope').inputValue(), 'Make add return the sum of both amounts in calculator.py.')
  assert.equal(await quick.locator('.summary').innerText(), 'DEV builds it, in this chat.')
  assert.match(await quick.locator('.from').innerText(), /Filled in by\s*DEV/)
  assert.equal(await quick.getByLabel('Acceptance criteria').count(), 0)
  // DEV's chat starts a fix; new work is PLN's to plan.
  assert.deepEqual(await kinds(quick), ['Quick fix'])
  assert.equal(await focused(), 'Start quick fix')
  assert.equal(await quick.locator('.limits').innerText(), '1 model turn, plus a job follow-up if needed')
  assert.equal(await quick.getByLabel(/Wake .* when jobs finish/).count(), 0)
  // The block is gone from the reply; the chat reads as prose.
  assert.equal(await log.locator('.markdown').last().innerText(), 'add subtracts where it should sum. One line in calculator.py.')
  assert.equal(await launched(), 0)
  await looks('role-quick-fix', quick)
  console.log('✓ A role\'s reply opens the form by itself, filled in, with Start in focus')

  // ---- Dismissed: the proposal stays on its message. Open brings the same form back.
  await page.keyboard.press('Escape')
  await quick.waitFor({ state: 'hidden' })
  await card.waitFor()
  assert.match(await card.innerText(), /^Quick fix · Make add return the sum of both amounts in calculator\.py\./)
  assert.equal(await launched(), 0)
  await looks('card')
  await page.reload()
  await card.waitFor()
  await page.waitForTimeout(400)
  assert.equal(await any.count(), 0, 'a proposal read later does not pop up')
  await card.getByRole('button', { name: 'Open' }).click()
  await quick.waitFor()
  assert.equal(await focused(), 'Start quick fix')
  // What the form shows is what starts: an edit made here is the request.
  await quick.getByLabel('Scope').fill('Make add return the sum.')
  await quick.getByRole('button', { name: 'Start quick fix' }).focus()
  await page.keyboard.press('Enter')
  await quick.waitFor({ state: 'hidden' })
  await started.waitFor()
  assert.equal(await card.count(), 0)
  assert.match(await started.innerText(), /^Started · Quick fix #1 · Make add return the sum\.\s*View$/)
  await looks('started')
  const build = (await work()).mini_sprints.find(run => run.prompt === 'Make add return the sum.')
  assert(build && build.conversation_id === chats.quick && build.workload === 'quick' && !build.delivery, JSON.stringify(build))
  console.log('✓ Escape leaves a card with Open; Enter on the reopened form starts exactly what it shows')

  // ---- Mini-sprint: the person says go and it runs. No form. The chat shows
  // what started, on which models, on whose word, and how to stop it.
  await open(chats.mini)
  await tell(say.mini)
  await started.waitFor()
  assert.equal(await any.count(), 0, 'a mini-sprint opens no form')
  assert.match(await started.innerText(), /^Started · Mini-sprint #2 · Round invoice totals to cents\./)
  assert.match(await started.innerText(), /You said “Go”\. Live drive is not set up on this dev target\. Left off\./)
  assert.equal((await started.locator('.seats li').allInnerTexts()).map(t => t.slice(0, 3)).join(' '), 'DEV REV PLN')
  const reviewed = (await work()).mini_sprints.find(run => run.prompt.startsWith('Round invoice totals to cents.'))
  assert(reviewed?.delivery && reviewed.conversation_id !== chats.mini && !reviewed.feature_id, JSON.stringify(reviewed))
  await tell(say.stop)
  const second = started.nth(1)
  await second.getByRole('button', { name: 'Cancel', exact: true }).waitFor()
  // The one question about merging is on its card, and holds nothing up.
  await second.getByRole('group', { name: 'Merging', exact: true }).waitFor()
  await looks('started-mini-sprint')
  await second.getByRole('button', { name: 'No', exact: true }).click()
  await deploys.first().waitFor({ state: 'hidden' })
  // Work and merge permission are independent, including while REV finishes a step.
  const held = (await work()).mini_sprints.find(run => run.prompt.includes('REV_WAIT'))
  const permission = async () => (await (await page.request.get(url + '/api/runs/' + held.id + '/merges')).json()).allowed
  await page.goto(url + '/?project=' + data.project + '&tab=sprints')
  const active = page.locator('[data-work="' + held.id + '"]')
  const control = name => active.getByRole('button', { name, exact: true })
  await control('Pause merges').waitFor()
  await control('Pause work').press('Enter')
  await control('Resume work').waitFor()
  assert.match(await active.innerText(), /A running step finishes first. Allowed merges can still go through./)
  assert.equal(await permission(), true)
  await control('Pause merges').click()
  await control('Allow merges').waitFor()
  assert((await work()).mini_sprints.find(run => run.id === held.id).on_hold)
  await control('Resume work').click()
  await control('Pause work').waitFor()
  assert.equal(await permission(), false)
  await control('Allow merges').click()
  await control('Pause merges').waitFor()
  assert.equal(await permission(), true)
  await open(chats.mini)
  const live = second.getByText('1 subagent running', { exact: true })
  await live.waitFor({ timeout: 20000 })
  await second.getByRole('button', { name: 'View', exact: true }).click()
  await page.locator('.review').first().waitFor()
  const receipt = new URL(page.url()).searchParams
  assert.equal(receipt.get('conversation'), held.conversation_id)
  assert.equal(receipt.get('review'), held.id)
  await open(chats.mini)
  await live.waitFor()
  await second.getByRole('button', { name: 'Cancel', exact: true }).click()
  await second.getByRole('button', { name: /Cancel|Stopping/ }).waitFor({ state: 'hidden', timeout: 20000 })
  await live.waitFor({ state: 'hidden' })
  const ended = (await work()).mini_sprints.find(run => run.prompt.includes('REV_WAIT'))
  assert(!ended.subagents)
  assert.equal(ended.status, 'cancelled', `the held mini-sprint ended by itself: ${JSON.stringify(ended)}`)
  console.log('✓ A mini-sprint starts on the person\'s go, without a form, and stops from the same place')

  // ---- Sprint from PLN: a new DEV chat, the feature attached, and merging on: it is part of the work.
  await open(chats.pln)
  await tell(say.sprint)
  const sprint = form('Start sprint')
  await sprint.waitFor()
  assert.equal(await sprint.locator('.summary').innerText(),
    'PLN plans, DEV builds up to 3 units, REV reviews and PLN reports, in a new DEV chat.')
  assert.equal(await sprint.getByLabel('DEV work units').inputValue(), '3')
  assert.match(await sprint.locator('.linked summary').innerText(), /Linked scope · Feature #2 · Tax line/)
  assert(await sprint.getByRole('checkbox', { name: /Merge when verified/ }).isChecked())
  assert.match(await sprint.locator('.from').innerText(), /Filled in by\s*PLN/)
  assert.equal(await sprint.locator('.seat').count(), 3)
  await looks('role-sprint', sprint)
  await sprint.getByRole('checkbox', { name: /Merge when verified/ }).uncheck()
  await sprint.getByText('the PR waits for you').waitFor()
  await page.keyboard.press('Escape')
  await card.waitFor()
  // A later proposal replaces the one left unanswered.
  await tell(say.again)
  await sprint.waitFor()
  assert.equal(await sprint.getByLabel('DEV work units').inputValue(), '2')
  assert(await sprint.getByRole('checkbox', { name: /Merge when verified/ }).isChecked())
  await sprint.getByRole('button', { name: 'Cancel', exact: true }).click()
  assert.equal(await card.count(), 1)
  assert.match(await card.innerText(), /^Sprint · Add a tax line to each invoice\./)
  // A reply that lands while the person types waits as a card.
  await tell(say.hold)
  await composer.fill('and one more thing')
  writeFileSync(data.release, '')
  await card.filter({ hasText: 'Round half up in add.' }).waitFor()
  await page.waitForTimeout(400)
  assert.equal(await any.count(), 0, 'the form does not open over a draft')
  assert.equal(await composer.inputValue(), 'and one more thing')
  assert.equal(await card.count(), 1)
  await composer.fill('')
  assert.equal(await launched(), 3)
  console.log('✓ PLN opens a sprint that merges what is approved; a newer proposal replaces it; a draft is not interrupted')

  // ---- The person starts it as shown.
  await open(chats.forged)
  await tell(say.forged)
  await sprint.waitFor()
  const merge = sprint.getByRole('checkbox', { name: /Merge when verified/ })
  assert(await merge.isChecked())
  assert(!await sprint.getByRole('checkbox', { name: 'YOLO' }).isChecked())
  assert.equal(await sprint.locator('.granted').count(), 0)
  assert.equal(await sprint.locator('.summary').innerText(),
    'PLN plans, DEV builds up to 3 units, REV reviews and PLN reports, in a new DEV chat.')
  await page.keyboard.press('Escape')
  const proposed = log.locator('article').filter({ has: card })
  await proposed.getByRole('button', { name: 'Open' }).click()
  const project = url + '/api/projects/' + data.project
  const spec = await page.request.post(project + '/docs', {
    data: { kind: 'spec', feature_id: data.tax,
      title: 'Tax rule', body: 'List tax under the subtotal.' },
  })
  assert(spec.ok(), await spec.text())
  await sprint.getByText('Linked scope changed.', { exact: false }).waitFor()
  assert(await sprint.getByRole('button', { name: 'Start sprint' }).isDisabled())
  await sprint.getByText('Use current scope').click()
  // A refused submit leaves the proposal available on its source reply.
  await page.route('**/api/projects/*/runs', route => route.fulfill({ status: 409, json: { error: 'Check the latest plan.' } }), { times: 1 })
  await sprint.getByRole('button', { name: 'Start sprint' }).click()
  await sprint.getByText('Check the latest plan.').waitFor()
  await page.keyboard.press('Escape')
  await page.reload()
  await proposed.getByRole('button', { name: 'Open' }).click()
  const refresh = page.waitForResponse(async response => response.url() === project + '/plan' &&
    (await response.json()).flags.some(f => f.title === 'Unrelated issue'))
  const flag = await page.request.post(project + '/flags', { data: { title: 'Unrelated issue', body: '' } })
  assert(flag.ok(), await flag.text())
  await refresh
  assert(await sprint.getByRole('button', { name: 'Start sprint' }).isEnabled())
  await sprint.getByRole('button', { name: 'Start sprint' }).click()
  await sprint.waitFor({ state: 'hidden' })
  // A started sprint shows on the board.
  await page.locator('.board article').getByText('Sprint #4 · Add a tax line to each invoice.', { exact: true }).waitFor()
  const board = page.url()
  const exact = (await work()).sprints.find(r => r.work_ref.number === 4)
  const launches = []
  const monitor = req => { if (req.method() === 'POST' && req.url().endsWith('/runs')) launches.push(req.url()) }
  page.on('request', monitor)
  await open(chats.forged)
  const reply = log.locator('article').filter({ has: started })
  const go = reply.getByRole('button', { name: 'Go to sprint' })
  await go.waitFor()
  await page.reload()
  await go.waitFor()
  assert.equal(await reply.getByRole('button', { name: 'Start sprint from plan' }).count(), 0)
  await go.press('Enter')
  await page.locator('.review').waitFor()
  assert.equal(new URL(page.url()).searchParams.get('review'), exact.id)
  assert.equal(new URL(page.url()).searchParams.get('conversation'), exact.conversation_id)
  assert.deepEqual(launches, [])
  page.off('request', monitor)
  await page.goto(board)
  console.log('✓ Cancel and refusal keep the proposal. Its saved reply opens the exact sprint without launching again.')

  // ---- The person's own button on Sprints opens the same form, empty.
  await page.getByRole('button', { name: 'Start sprint' }).click()
  await sprint.waitFor()
  assert.equal(await sprint.locator('.from').count(), 0)
  assert.equal(await sprint.getByLabel('Scope').inputValue(), '')
  assert(await sprint.getByLabel('Scope').evaluate(el => el === document.activeElement))
  assert(await sprint.getByRole('button', { name: 'Start sprint' }).isDisabled())
  assert(await merge.isChecked(), 'the person\'s own form keeps its default')
  assert.equal(await sprint.locator('.summary').innerText(), 'PLN plans, DEV builds, REV reviews and PLN reports, in a new DEV chat.')
  await sprint.getByLabel('Scope').fill('Print the invoice as a PDF.')
  await sprint.getByLabel('Acceptance criteria').fill('The PDF lists every line and the total.')
  await looks('button', sprint)
  assert.deepEqual(await kinds(sprint), ['Quick fix', 'Sprint'])
  await sprint.getByRole('group', { name: 'Kind of work' }).getByRole('button', { name: 'Quick fix' }).click()
  await quick.waitFor()
  assert.equal(await quick.locator('.summary').innerText(), 'DEV builds it, in a new DEV chat.')
  assert.equal(await quick.getByLabel('Scope').inputValue(), 'Print the invoice as a PDF.')
  assert.equal(await quick.getByRole('checkbox', { name: /Merge when verified/ }).count(), 0)
  await quick.getByRole('button', { name: 'Cancel', exact: true }).click()
  assert.equal(await launched(), 4)
  console.log('✓ Start sprint opens the same form; its kinds switch in place and nothing starts on Cancel')

  // ---- A form from a turn nobody watched waits in Check in until it is looked at.
  const post = async (path, body) => {
    const res = await page.request.post(url + '/api/' + path, { data: body })
    assert(res.ok(), await res.text())
  }
  await post('projects/' + data.project + '/runs', { kind: 'ask', conversation_id: chats.pln, prompt: say.again, request_id: crypto.randomUUID() })
  const waits = async () => (await (await page.request.get(url + '/api/check-in')).json()).launches?.length ?? 0
  for (let i = 0; !await waits() && i < 80; i++) await page.waitForTimeout(250)
  await page.getByRole('button', { name: /^Check in/ }).click()
  const item = page.locator('article').filter({ hasText: 'Sprint ready to start' })
  await item.waitFor()
  assert.match(await item.innerText(), /PLN[\s\S]*Add a tax line to each invoice\./)
  await looks('check-in-form')
  await item.getByRole('button', { name: 'Look at it' }).click()
  await card.waitFor()
  for (let i = 0; await waits() && i < 40; i++) await page.waitForTimeout(250)
  assert.equal(await waits(), 0, 'seen in the chat')
  assert.equal(await launched(), 4)
  console.log('✓ A form nobody watched waits in Check in until the person looks at it')

  // ---- Where merging deploys, a sprint leaves its pull request to the person,
  // also in a page that was open before someone said so.
  await page.goto(url + '/?project=' + data.project + '&tab=sprints')
  await page.getByRole('button', { name: 'Start sprint' }).click()
  await sprint.waitFor()
  await merge.and(page.locator(':checked')).waitFor()
  await page.keyboard.press('Escape')
  await post('projects/' + data.project + '/merge-settings', { merge_deploys: true })
  await page.getByRole('button', { name: 'Start sprint' }).click()
  await sprint.waitFor()
  await sprint.getByText('The finished PR waits for you to merge it.').waitFor()
  assert.equal(await merge.count(), 0)
  // An untouched form leaves it to the project.
  let sent
  await page.route('**/api/projects/*/runs', route => { sent = route.request().postDataJSON(); return route.fulfill({ status: 400, json: { error: 'Refused by the test.' } }) })
  await sprint.getByLabel('Scope').fill('Print the invoice as a PDF.')
  await sprint.getByLabel('Acceptance criteria').fill('The PDF lists the total.')
  await sprint.getByRole('button', { name: 'Start sprint' }).click()
  while (!sent) await page.waitForTimeout(50)
  assert.equal(sent.merge_approved, null)
  await page.unroute('**/api/projects/*/runs')
  await page.keyboard.press('Escape')
  console.log('✓ Where merging deploys, the form says the PR waits for a click')
}
