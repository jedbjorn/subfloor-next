import { strict as assert } from 'node:assert'
import { writeFileSync } from 'node:fs'

// The panel beside the chat: it opens by itself on a desktop and never on a
// phone, sends a section, pages a long list, carries earlier questions over
// and answers a put-off one on the Flags page.
export async function questions(page, browser, url, { project, ready }, shot) {
  const api = async (path, body) => {
    const response = await fetch(url + '/api/' + path, body && {
      method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body),
    })
    assert(response.ok, path + ' returned ' + response.status)
    return response.json()
  }
  const kit = where => {
    const button = (name, scope = where) => scope.getByRole('button', { name, exact: true })
    const panel = where.getByRole('complementary', { name: /^Questions from DEV, \d+ open$/ })
    return { button, panel, widget: where.locator('.dock').getByRole('button', { name: /Show the questions$/ }),
      fold: panel.getByRole('button', { name: /Fold the questions away$/ }), message: where.getByLabel('Message', { exact: true }),
      card: name => panel.getByRole('region', { name }) }
  }
  const { button, panel, widget, fold, message, card } = kit(page)
  const start = prompt => api('projects/' + project + '/runs', { kind: 'ask', prompt, selection: { provider: 'codex', workload: 'medium' } })
  const open = async () => (await api('questions?project=' + project)).questions.filter(q => q.status === 'open').length
  const until = async (what, check) => {
    for (let n = 0; n < 150; n++) {
      if (await check()) return
      await page.waitForTimeout(100)
    }
    assert.fail(what)
  }
  const theme = async (name, where = page) => {
    await api('preferences', { theme: name })
    await where.waitForFunction(value => document.documentElement.dataset.theme === value, name)
  }
  const fits = async (where, name) => {
    await where.evaluate(() => document.fonts.ready)
    const wide = await where.locator('body, main, aside.panel, aside.panel .body, aside.panel .q, aside.panel .foot, .composer')
      .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => [el.className || el.tagName, el.scrollWidth, el.clientWidth]))
    assert.deepEqual(wide, [], 'overflow in ' + name)
  }
  // Let the panel's movement end before a picture.
  const picture = async name => { await page.waitForTimeout(400); await shot(name) }

  await page.setViewportSize({ width: 1440, height: 900 })
  const first = await start('Draft the finance report.')
  await page.goto(url + '/?conversation=' + first.conversation_id)
  await message.waitFor()
  await theme('Light')

  // It opens while the agent goes on, and the chat stays usable beside it.
  await panel.getByRole('heading', { name: 'DEV 1 asks' }).waitFor()
  await panel.getByRole('img', { name: 'Keeps working' }).waitFor()
  assert.equal(await message.isEnabled(), true)
  await picture('questions-light')
  const [side, log] = [await panel.boundingBox(), await message.boundingBox()]
  assert(side.x >= log.x + log.width && side.x + side.width <= 1441, 'right of the chat')
  await fits(page, '1440')
  const submit = panel.locator('.submit')
  assert(await submit.isDisabled())
  // The keyboard: 2 chooses, Enter goes on, a comment, Enter goes on.
  await card('Question 1, Layout').getByRole('button', { name: /^1 of 2: Summary first\. Recommended by DEV/ }).focus()
  await page.keyboard.press('2')
  assert.equal(await card('Question 1, Layout').getByRole('button', { name: /^2 of 2/ }).getAttribute('aria-pressed'), 'true')
  await page.keyboard.press('Enter')
  assert(await card('Question 2, Period').getByRole('button', { name: /^1 of 2/ }).evaluate(el => el === document.activeElement))
  await card('Question 1, Layout').getByLabel('Comment on question 1').fill('Keep it to one page')
  assert.equal(await submit.innerText(), 'Submit 1 · defer 2')
  await button('You decide', card('Question 2, Period')).click()
  await card('Question 2, Period').getByText('DEV takes this').waitFor()
  assert.equal(await submit.innerText(), 'Submit 2 · defer 1')
  assert.equal(await submit.getAttribute('aria-label'), 'Submit 2 answers and defer 1: a low-priority flag each')
  // Discuss names the question in the message box; the panel stays.
  await card('Question 3, Currency').getByRole('button', { name: 'Discuss question 3 in the chat' }).click()
  assert.match(await message.inputValue(), /^About Q\d+ \(Currency\): $/)
  await message.fill('')
  // Folding leaves one control just above the message box's left corner.
  await panel.getByRole('button', { name: /^1 of 3/ }).first().focus()
  await page.keyboard.press('Escape')
  await panel.waitFor({ state: 'hidden' })
  await widget.waitFor()
  assert.equal(await widget.getAttribute('aria-label'), '3 questions open, 2 not sent. Show the questions')
  await page.waitForTimeout(400)
  const [mark, box] = [await widget.boundingBox(), await page.locator('.composer').first().boundingBox()]
  assert(mark.y + mark.height <= box.y + box.height && mark.x - box.x < 60, JSON.stringify([mark, box]))
  await picture('questions-folded')
  // What is not sent stays on this device, and so does the fold.
  await page.reload()
  await widget.click()
  await panel.waitFor()
  assert.equal(await card('Question 1, Layout').getByLabel('Comment on question 1').inputValue(), 'Keep it to one page')
  assert.equal(await submit.innerText(), 'Submit 2 · defer 1')
  await theme('Dark')
  await picture('questions-dark')
  writeFileSync(ready, '')
  await submit.click()
  await panel.waitFor({ state: 'detached', timeout: 15000 }).catch(() => panel.waitFor({ state: 'hidden' }))
  const answers = page.getByRole('region', { name: 'Your answers' })
  await answers.getByText('You answered 2 of 3').waitFor()
  assert.match(await answers.innerText(), /Full details · Keep it to one page[\s\S]*DEV decides[\s\S]*1 deferred/)
  assert.equal(await open(), 0)
  await picture('questions-answered')
  console.log('✓ The panel opens beside a working agent, folds to its widget, keeps unsent answers and submits a section')

  // The Flags page answers a question that was put off, in place.
  await page.goto(url + '/?project=' + project + '&tab=flags')
  const flag = page.getByRole('article').filter({ hasText: 'Which currency do the totals use?' }).first()
  await button('Answer', flag).click()
  await flag.getByRole('button', { name: '3 of 3: Both' }).click()
  await picture('questions-flag')
  assert.doesNotMatch(await flag.innerText(), /Question from|\d{4}-\d\d-\d\d/)
  await button('Send to DEV', flag).click()
  await flag.getByText('Sent to DEV').waitFor()
  await picture('questions-flag-sent')
  await until('the flag is resolved', async () => (await api('projects/' + project + '/plan')).flags.every(f => f.resolved))
  await until('the answer arrived', async () => (await api('questions?project=' + project)).questions.every(q => q.delivered !== false))
  console.log('✓ A put-off question is answered from its flag, which resolves it')

  // A long list has pages. Next only moves; Submit sends the page.
  const second = await start('Plan the export.')
  await page.goto(url + '/?conversation=' + second.conversation_id)
  await panel.getByRole('button', { name: 'Questions 1 to 10, 10 open' }).waitFor()
  await fits(page, 'pages')
  await card('Question 1, Column 1').getByRole('button', { name: /^1 of 2/ }).click()
  await panel.getByRole('button', { name: 'Next', exact: true }).click()
  await card('Question 11, Column 11').waitFor()
  assert.equal(await open(), 12)
  await panel.getByRole('button', { name: 'Questions 1 to 10, 10 open, 1 not sent' }).waitFor()
  await button('Previous page', panel).click()
  await picture('questions-pages')
  assert.equal(await submit.innerText(), 'Submit 1 · defer 9')
  await button('You decide', card('Question 2, Column 2')).click()
  for (let n = 3; n <= 10; n++) await card(`Question ${n}, Column ${n}`).getByRole('button', { name: /^2 of 2/ }).click()
  assert.equal(await submit.innerText(), 'Submit')
  await submit.click()
  await card('Question 11, Column 11').waitFor()
  await until('two left', async () => await open() === 2)
  console.log('✓ A long list goes page by page')

  // A new chat of the role carries them over; another role's does not.
  await page.getByRole('button', { name: 'New chat', exact: true }).first().click()
  // Enter takes the usual preset, and what is typed next lands in the message.
  await page.getByRole('dialog', { name: 'Choose lead model' }).waitFor()
  await page.keyboard.press('Enter')
  await page.getByRole('dialog', { name: 'Choose lead model' }).waitFor({ state: 'hidden' })
  await page.keyboard.type('Go on')
  assert.equal(await message.inputValue(), 'Go on')
  await message.fill('')
  await panel.getByRole('heading', { name: 'From earlier chats' }).waitFor()
  assert.deepEqual(await panel.locator('.row-open').evaluateAll(all => all.map(row => row.innerText.match(/column (\d+)/)[1])), ['11', '12'], 'as they were asked')
  assert.equal(await submit.count(), 0)
  await panel.getByRole('button', { name: /Which rule applies to column 11/ }).click()
  await picture('questions-earlier')
  await page.setViewportSize({ width: 1280, height: 800 })
  const row = await button('Mixed helpers', page.locator('.split-view')).boundingBox()
  const model = await button('Choose lead model').boundingBox()
  assert(Math.abs(row.y + row.height / 2 - model.y - model.height / 2) < 6, 'one row under the message beside the panel')
  await picture('questions-earlier-1280')
  await page.setViewportSize({ width: 1440, height: 900 })
  await button('Defer all', panel).click()
  await panel.getByText('2 deferred').waitFor()
  assert.equal(await page.locator('.split-view.asks').count(), 1, 'the row under the message keeps its place while the panel is out')
  await button('Undo', panel).click()
  await panel.getByRole('button', { name: /Which rule applies to column 12/ }).waitFor()
  assert.equal(await open(), 2)
  await page.locator('.rail').getByRole('button', { name: /^PLN\b/ }).click()
  await panel.waitFor({ state: 'detached' }).catch(() => panel.waitFor({ state: 'hidden' }))
  assert.equal(await widget.count(), 0)
  console.log('✓ A new chat of the same role shows what is open from earlier chats')

  // The agent turns the choices of a question around: the pick on it goes, the words stay.
  await page.goto(url + '/?conversation=' + second.conversation_id)
  await panel.getByRole('button', { name: 'Questions 11 to 12, 2 open' }).click()
  await card('Question 12, Column 12').getByRole('button', { name: /^2 of 2: Full details/ }).click()
  await card('Question 12, Column 12').getByLabel('Comment on question 12').fill('As in the contract')
  await card('Question 11, Column 11').getByRole('button', { name: /^1 of 2/ }).click()
  await start('Turn the choices of column 12 around.')
  await card('Question 12, Column 12').getByRole('button', { name: /^2 of 2: Summary first/ }).waitFor()
  assert.equal(await card('Question 12, Column 12').locator('.opt[aria-pressed=true]').count(), 0)
  assert.equal(await card('Question 12, Column 12').getByLabel('Comment on question 12').inputValue(), 'As in the contract')
  assert.equal(await card('Question 11, Column 11').locator('.opt[aria-pressed=true]').count(), 1)
  await picture('questions-changed')
  await card('Question 12, Column 12').getByLabel('Comment on question 12').fill('')
  await card('Question 11, Column 11').getByRole('button', { name: /^1 of 2/ }).click()
  console.log('✓ A rewritten question lets go of the pick made on the old one')

  // A phone: only the widget until the person opens it, then the whole chat.
  const phone = await browser.newPage({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
  const issues = []
  phone.on('pageerror', e => issues.push(e.message))
  phone.setDefaultTimeout(7500)
  const small = kit(phone)
  const snap = async name => {
    await phone.waitForTimeout(400)
    if (process.env.SF_SCREENSHOTS) await phone.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png' })
  }
  await phone.goto(url + '/?conversation=' + second.conversation_id)
  await small.widget.waitFor()
  assert.equal(await small.panel.count(), 0)
  await fits(phone, 'phone chat')
  await snap('phone-widget')
  await small.widget.click()
  await small.card('Question 11, Column 11').waitFor()
  await fits(phone, 'phone panel')
  await snap('phone-questions-dark')
  await theme('Light', phone)
  await snap('phone-questions-light')
  await small.fold.click()
  await small.widget.waitFor()
  await small.widget.click()
  await small.card('Question 11, Column 11').getByRole('button', { name: /^1 of 2/ }).click()
  await phone.setViewportSize({ width: 320, height: 640 })
  await fits(phone, '320')
  await small.panel.locator('.submit').click()
  await until('none left', async () => await open() === 0)
  await phone.getByRole('region', { name: 'Your answers' }).last().waitFor()
  assert.deepEqual(issues, [])
  await phone.close()
  console.log('✓ On a phone the widget opens the panel, and nothing else does')

  // Answer an earlier planner from the other numbered chat. The receipt
  // belongs to the source alone, and the sender's open draft stays put.
  const path = 'projects/' + project
  await api(path + '/team', { mode: 'large' })
  const planner = (lane, prompt) => api(path + '/runs', { kind: 'ask', role: 'PLN', lane, prompt,
    selection: { provider: 'codex', workload: 'medium' } })
  const source = await planner(2, 'Settle the totals.')
  await until('older question open', async () => await open() === 1)
  const viewed = await planner(1, 'Separate planner chat.')
  const read = turn => api('state?conversation=' + turn.conversation_id)
  await until('ready to type', async () => (await read(viewed)).runs[0].status === 'complete')
  await page.goto(url + '/?conversation=' + viewed.conversation_id)
  await message.fill('Draft in PLN 1')
  const earlier = page.getByRole('complementary', { name: /Questions from PLN/ })
  await earlier.getByText('PLN 2 · Settle the totals.').waitFor()
  await earlier.getByRole('button', { name: /What precision applies/ }).click()
  await earlier.getByRole('button', { name: /^1 of 2/ }).click()
  await earlier.locator('.submit').click()
  await until('answer in the original chat', async () => (await read(source)).runs.some(r => r.answers?.length))
  assert.equal((await read(viewed)).runs.length, 1)
  assert.equal(new URL(page.url()).searchParams.get('conversation'), viewed.conversation_id)
  assert.equal(await message.inputValue(), 'Draft in PLN 1')
  console.log('✓ Answering PLN 2 from PLN 1 leaves the foreground conversation and draft in place')
}
