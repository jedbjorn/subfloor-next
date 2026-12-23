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
  assert.match(await quick.locator('.limits').innerText(), /^1 model turn · /)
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
  assert.match(await started.innerText(), /^Started · Mini-sprint #1 · Make add return the sum\.\s*View$/)
  await looks('started')
  const build = (await work()).mini_sprints.find(run => run.prompt === 'Make add return the sum.')
  assert(build && build.conversation_id === chats.quick && build.workload === 'quick' && !build.delivery, JSON.stringify(build))
  console.log('✓ Escape leaves a card with Open; Enter on the reopened form starts exactly what it shows')

  // ---- Mini-sprint: a corrected value is said in one line, the rest is as proposed.
  await open(chats.mini)
  await tell(say.mini)
  const mini = form('Start mini-sprint')
  await mini.waitFor()
  assert.equal(await mini.getByLabel('Scope').inputValue(), 'Round invoice totals to cents.')
  assert.equal(await mini.getByLabel('Acceptance criteria').inputValue(), '2.005 + 1 shows 3.01.')
  assert.equal(await mini.locator('.summary').innerText(), 'DEV builds, REV reviews and PLN concludes, in a new DEV chat.')
  assert.deepEqual(await mini.locator('.notes li').allInnerTexts(), [
    'REV preset is quick, medium or big. Kept your default.', 'Live drive is not set up on this dev target. Left off.'])
  const drive = mini.getByRole('checkbox', { name: /Live drive/ })
  assert(!await drive.isChecked() && await drive.isDisabled())
  assert.equal(await mini.locator('.seat').count(), 3)
  assert.deepEqual(await kinds(mini), ['Mini-sprint', 'Sprint'])
  await looks('role-mini-sprint', mini)
  await mini.getByRole('button', { name: 'Start mini-sprint' }).click()
  await mini.waitFor({ state: 'hidden' })
  await started.waitFor()
  const reviewed = (await work()).mini_sprints.find(run => run.prompt.startsWith('Round invoice totals to cents.'))
  assert(reviewed?.delivery && reviewed.conversation_id !== chats.mini, JSON.stringify(reviewed))
  console.log('✓ A mini-sprint opens with its correction noted and starts reviewed work')

  // ---- Sprint from PLN: a new DEV chat, the feature attached, and merging on in the person's words.
  await open(chats.pln)
  await tell(say.sprint)
  const sprint = form('Start sprint')
  await sprint.waitFor()
  assert.equal(await sprint.locator('.summary').innerText(),
    'PLN plans, DEV builds up to 3 units, REV reviews and PLN reports, in a new DEV chat.')
  assert.equal(await sprint.getByLabel('DEV work units').inputValue(), '3')
  assert.match(await sprint.locator('.linked summary').innerText(), /Linked scope · Feature #2 · Tax line/)
  assert(await sprint.getByRole('checkbox', { name: /Merge approved units/ }).isChecked())
  assert.equal(await sprint.locator('.granted').innerText(),
    'Merge approved units is on: you said “Merge the units when their checks pass”.')
  assert.match(await sprint.locator('.from').innerText(), /Filled in by\s*PLN/)
  assert.equal(await sprint.locator('.seat').count(), 3)
  await looks('role-sprint', sprint)
  // Unticked, the line about the person's words goes with it.
  await sprint.getByRole('checkbox', { name: /Merge approved units/ }).uncheck()
  assert.equal(await sprint.locator('.granted').count(), 0)
  await page.keyboard.press('Escape')
  await card.waitFor()
  // A later proposal replaces the one left unanswered.
  await tell(say.again)
  await sprint.waitFor()
  assert.equal(await sprint.getByLabel('DEV work units').inputValue(), '2')
  assert(!await sprint.getByRole('checkbox', { name: /Merge approved units/ }).isChecked())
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
  assert.equal(await launched(), 2)
  console.log('✓ PLN opens a sprint with the person\'s merge words shown; a newer proposal replaces it; a draft is not interrupted')

  // ---- A role's own "merge": true ticks nothing.
  await open(chats.forged)
  await tell(say.forged)
  await sprint.waitFor()
  const merge = sprint.getByRole('checkbox', { name: /Merge approved units/ })
  assert(!await merge.isChecked())
  assert(!await sprint.getByRole('checkbox', { name: 'YOLO' }).isChecked())
  assert.equal(await sprint.locator('.granted').count(), 0)
  assert.equal(await sprint.locator('.summary').innerText(),
    'PLN plans, DEV builds up to 3 units, REV reviews and PLN reports, in a new DEV chat.')
  await page.waitForTimeout(550)
  await sprint.getByRole('button', { name: 'Start sprint' }).click()
  await sprint.waitFor({ state: 'hidden' })
  // A started sprint shows on the board.
  await page.locator('.board article').getByText('Sprint #3 · Add a tax line to each invoice.', { exact: true }).waitFor()
  console.log('✓ Merging stays off when only the role wrote it')

  // ---- The person's own button on Sprints opens the same form, empty, for any kind.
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
  assert.deepEqual(await kinds(sprint), ['Quick fix', 'Mini-sprint', 'Sprint'])
  await sprint.getByRole('group', { name: 'Kind of work' }).getByRole('button', { name: 'Quick fix' }).click()
  await quick.waitFor()
  assert.equal(await quick.locator('.summary').innerText(), 'DEV builds it, in a new DEV chat.')
  assert.equal(await quick.getByLabel('Scope').inputValue(), 'Print the invoice as a PDF.')
  assert.equal(await quick.getByRole('checkbox', { name: /Merge approved units/ }).count(), 0)
  await quick.getByRole('group', { name: 'Kind of work' }).getByRole('button', { name: 'Mini-sprint' }).click()
  await mini.waitFor()
  assert.equal(await mini.locator('.summary').innerText(), 'DEV builds, REV reviews and PLN concludes, in a new DEV chat.')
  assert.equal(await mini.getByLabel('Scope').inputValue(), 'Print the invoice as a PDF.')
  assert.equal(await mini.locator('.seat').count(), 3)
  await mini.getByRole('button', { name: 'Cancel', exact: true }).click()
  assert.equal(await launched(), 3)
  console.log('✓ Start sprint opens the same form; its kinds switch in place and nothing starts on Cancel')
}
