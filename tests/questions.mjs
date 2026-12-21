import { strict as assert } from 'node:assert'

export async function questions(page, browser, url, { project, other, turn, batch }, shot) {
  const button = (where, name) => where.getByRole('button', { name, exact: true })
  const card = where => where.getByRole('region', { name:'Live question' })
  const receipt = where => where.getByRole('region', { name:'Question receipt' })
  const message = where => where.getByLabel('Message', { exact:true })
  const own = where => card(where).getByRole('textbox')
  const ask = 'Choose a report layout'
  const first = 'How should the report open?'
  const second = 'Which period should it cover?'
  const api = async (path, body) => {
    const response = await fetch(url + '/api/' + path, body && {
      method:'POST', headers:{ 'content-type':'application/json' }, body:JSON.stringify(body),
    })
    assert(response.ok, path + ' returned ' + response.status)
    return response.json()
  }
  const state = id => api('state?conversation=' + id)
  const start = (prompt, settings = {}) => api('projects/' + project + '/runs',{kind:'ask',prompt,...settings})
  const chat = run => url + '/?conversation=' + run.conversation_id
  const theme = async (where, name) => {
    await api('preferences', {theme:name})
    await where.waitForFunction(value => document.documentElement.dataset.theme === value, name)
  }
  const phone = await browser.newPage({viewport:{width:390,height:844}, hasTouch:true})
  const issues = []
  phone.on('pageerror', e => issues.push(e.message))
  phone.setDefaultTimeout(7500)
  const snap = async name => {
    if (!process.env.SF_SCREENSHOTS) return
    // Let Chromium finish drawing the transient touch highlight.
    await phone.waitForTimeout(300)
    await phone.screenshot({path:process.env.SF_SCREENSHOTS + '/' + name + '.png',animations:'disabled'})
  }
  const fits = async (where, height) => {
    await where.evaluate(() => document.fonts.ready)
    const overflow = await where.locator('body, main, .scroll, .live-question, fieldset, legend, footer, .exchange, dialog article')
      .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => [el.tagName, el.scrollWidth, el.clientWidth]))
    assert.deepEqual(overflow, [])
    const actions = card(where).locator('footer')
    const bounds = await actions.boundingBox()
    assert(bounds && bounds.y >= 0 && bounds.y + bounds.height <= height + 1, JSON.stringify(bounds))
    const lines = await actions.locator('.small .grow').evaluate(el => {
      const range = document.createRange()
      range.selectNodeContents(el)
      return new Set([...range.getClientRects()].map(r => Math.round(r.top))).size
    })
    assert(lines > 0 && lines <= 3, 'Guidance uses ' + lines + ' lines')
  }
  const posts = []
  async function keyboard(field) {
    await field.focus()
    await phone.evaluate(() => {
      Object.defineProperty(visualViewport,'height',{value:365, configurable:true})
      visualViewport.dispatchEvent(new Event('resize'))
    })
    await phone.waitForFunction(() => document.querySelector('#app').clientHeight === 365)
    // The resized transcript uses a ResizeObserver to bring the focused
    // field into view. Check against the actual header and sticky footer.
    await phone.waitForFunction(() => {
      const input = document.activeElement
      const transcript = input.closest('.scroll')
      const footer = transcript?.querySelector('.live-question footer')
      if (!input.matches('.live-question input[type=text]') || !footer) return false
      const box = input.getBoundingClientRect()
      return box.top >= transcript.getBoundingClientRect().top &&
        box.bottom <= footer.getBoundingClientRect().top &&
        document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2) === input
    }, null, {timeout: 2000})
    await fits(phone,365)
    await phone.evaluate(() => {
      delete visualViewport.height
      visualViewport.dispatchEvent(new Event('resize'))
    })
    await phone.waitForFunction(() => document.querySelector('#app').clientHeight === 680)
  }
  let reads = 0
  for (const client of [page, phone]) {
    client.on('request', request => {
      const path = new URL(request.url()).pathname
      if (request.method() === 'POST') posts.push({ path, data:request.postDataJSON() })
      else if (['/api/questions','/api/state','/api/check-in'].includes(path)) reads++
    })
  }
  const check = button(phone,'Check in')
  const panel = phone.getByRole('dialog',{name:'Check in'})
  const answer = button(phone,'Answer')
  const close = async () => {
    await check.tap()
    await panel.getByText('No questions waiting.').waitFor()
    await button(panel,'Close').tap()
  }
  try {
    await page.goto(url + '/?conversation=' + turn.conversation_id)
    await card(page).getByText(first, {exact:false}).waitFor()
    await fits(page,850)
    assert(await button(page,'Steer agent').isHidden())
    assert(await button(page,'Cancel').isVisible())
    assert.equal(await page.locator('.current .thinking').count(),0)
    await shot('question')
    await phone.goto(url + '/?project=' + other + '&draft=DEV')
    await message(phone).fill('Keep this export draft for later')
    await check.tap()
    await panel.getByText(first).waitFor()
    assert.equal(await button(panel,'Set aside').count(),0)
    await panel.getByRole('timer').waitFor()
    await snap('question-check-in')
    await button(panel,'Answer in chat').tap()
    await card(phone).waitFor()
    assert.equal(new URL(phone.url()).searchParams.get('conversation'),turn.conversation_id)
    await phone.goBack()
    await message(phone).waitFor()
    assert.equal(await message(phone).inputValue(),'Keep this export draft for later')
    await phone.goForward()
    await card(phone).waitFor()
    await phone.reload()
    await card(phone).getByText(second, {exact:false}).waitFor()
    await fits(phone,844)
    assert(await answer.isDisabled())
    assert.equal(await card(phone).getByRole('radio').count(),4)
    assert.equal(await card(phone).locator('.help-link').count(),0)
    const timer = card(phone).getByRole('timer')
    const before = reads
    const initial = await timer.innerText()
    await phone.waitForFunction(value => document.querySelector('.live-question [role=timer]').innerText !== value, initial)
    assert.equal(reads, before, 'The countdown should use the existing server clock')
    const summary = card(phone).getByRole('radio',{name:/Summary first/})
    await summary.tap()
    assert(await answer.isDisabled())
    await own(phone).nth(0).fill('Show trends')
    assert(!await summary.isChecked())
    await summary.tap()
    assert.equal(await own(phone).nth(0).inputValue(),'')
    await card(phone).getByText('Last week',{exact:false}).tap()
    await own(phone).nth(1).fill('Last quarter')
    assert.equal(await card(phone).getByRole('radio',{checked:true}).count(),1)
    await snap('question-phone')
    await theme(phone,'Light')
    await phone.setViewportSize({width:320,height:680})
    await fits(phone,680)
    await snap('question-small')
    await own(phone).nth(1).fill('水'.repeat(1366))
    await card(phone).getByRole('alert').waitFor()
    assert(await answer.isDisabled())
    await own(phone).nth(1).fill('Last quarter')
    await keyboard(own(phone).nth(1))
    await button(phone,'Back to chats').tap()
    await phone.locator('.threads .item').filter({ has: phone.getByLabel('Live question', { exact: true }) }).tap()
    assert.equal(await own(phone).nth(1).inputValue(),'Last quarter')
    assert(await summary.isChecked())
    await phone.context().setOffline(true)
    await phone.getByText(/Showing last known activity/).waitFor()
    assert(await answer.isDisabled())
    await phone.context().setOffline(false)
    await phone.getByText(/Showing last known activity/).waitFor({state:'hidden'})
    assert(await answer.isEnabled())
    await fits(page,850)
    await shot('question-light')
    assert.deepEqual(posts,[])
    // First request never arrives. The exact retry succeeds but loses its
    // HTTP response. Both tabs should settle on one durable exchange.
    await phone.route('**/api/runs/*/questions/*', async route => {
      if (posts.length === 2) assert((await route.fetch()).ok())
      await route.abort('connectionreset')
    }, {times:2})
    await answer.tap()
    await card(phone).getByRole('alert').filter({ hasText:'Retry' }).waitFor()
    await answer.tap()
    await receipt(page).getByText('Sent to Codex').waitFor()
    await receipt(phone).getByText('Last quarter').waitFor()
    assert.equal(posts.length,2)
    assert.deepEqual(posts[0],posts[1])
    assert.equal(posts[0].path,'/api/runs/' + turn.id + '/questions/' + batch)
    assert.deepEqual(posts[0].data.answers,[{choices:[0],text:''},{choices:[],text:'Last quarter'}])
    await page.getByText('Investigated in read-only mode.').first().waitFor()
    await page.reload()
    await receipt(page).getByText('Summary first').waitFor()
    assert.equal(await receipt(page).count(),1)
    assert.doesNotMatch(await receipt(page).innerText(),/Full details|Last month/)
    assert.equal((await state(turn.conversation_id)).runs.length,1)
    await close()
    await phone.setViewportSize({width:390,height:844})
    await snap('question-receipt')
    console.log('✓ CLI request, private Check in, touch, reconnect, scoped drafts, UTF-8 bounds and lost-reply retry')
    // A different client starts work while the desktop has an ordinary
    // unsent message. Selecting a choice must never dispatch that draft.
    const saved = 'Use the previous totals and finish now.'
    await message(page).fill(saved)
    const another = await start('Long running exports need a clearer summary. ' + ask + '.', {
      conversation_id:turn.conversation_id,
    })
    await card(page).waitFor()
    const firstOption = card(page).getByRole('radio').first()
    await firstOption.focus()
    await page.keyboard.press('Space')
    await page.keyboard.press('ArrowRight')
    assert(await card(page).getByRole('radio').nth(1).isChecked())
    await page.keyboard.press('Tab')
    assert(await own(page).evaluate(el => document.activeElement === el))
    await page.keyboard.press('Enter')
    assert.equal(posts.length,2)
    for (const role of ['Skip','Answer']) {
      await page.keyboard.press('Tab')
      assert.equal(await page.evaluate(() => document.activeElement.textContent.trim()),role)
    }
    await page.keyboard.press('Enter')
    await receipt(page).getByText('Full details').waitFor()
    await button(page,'Use for this turn').waitFor()
    assert.equal(await message(page).inputValue(),saved)
    assert(await button(page,'Steer agent').isDisabled())
    await button(page,'Use for this turn').click()
    await button(page,'Steer agent').click()
    await page.getByLabel('Accepted by Codex').waitFor()
    await page.locator('.reply .markdown').getByText(/Applied Use the previous totals/).waitFor()
    assert.equal(posts.length,4)
    assert.equal(posts[3].path,'/api/runs/' + another.id + '/steer')
    const continued = (await state(turn.conversation_id)).runs
    assert.equal(continued.length,2)
    assert(continued[1].context_stats.resumed)
    // The receipt's status is a glyph; its words are the accessible name.
    const log = await page.getByRole('log').evaluate(el => {
      const copy = el.cloneNode(true)
      for (const mark of copy.querySelectorAll('[aria-label]')) mark.append(mark.getAttribute('aria-label'))
      return copy.textContent
    })
    assert(log.indexOf('Full details') < log.indexOf('Accepted by Codex'))
    console.log('✓ Keyboard answer, separate draft, continued steering and chronological transcript on the original turn')

    await phone.setViewportSize({width:320,height:680})
    await button(phone,'Back to chats').tap()
    await button(phone,'New chat').tap()
    await message(phone).fill(ask + ' for monthly totals.')
    await button(phone,'Send message').tap()
    await card(phone).waitFor()
    await fits(phone,680)
    await snap('question-skip')
    const skipped = posts.at(-1)
    assert.equal(skipped.path, '/api/projects/' + project + '/runs')
    await own(phone).fill('Do not send this draft')
    await button(phone,'Skip').tap()
    await receipt(phone).getByText('Skipped').waitFor()
    assert.deepEqual(Object.keys(posts.at(-1).data).sort(),['id','skip'])
    assert(posts.at(-1).data.skip)
    await phone.reload()
    await receipt(phone).getByText('Skipped').waitFor()
    assert.doesNotMatch(await phone.getByRole('log').innerText(),/Do not send/)
    const cancel = await start(ask + ' for the invoice summary.')
    await phone.goto(chat(cancel))
    const unsent = 'Compare net and gross totals.'
    await own(phone).fill(unsent)
    await button(phone,'Cancel').tap()
    await receipt(phone).getByText('Interrupted').waitFor()
    assert.equal(posts.at(-1).path,'/api/runs/' + cancel.id + '/cancel')
    await phone.getByRole('log').locator('.status.cancelled').waitFor()
    await receipt(phone).getByText(unsent).waitFor()
    await phone.evaluate(() => {
      navigator.clipboard.writeText = async value => { window.copied = value }
    })
    await button(phone,'Copy unsent reply').tap()
    await receipt(phone).getByText('Copied').waitFor()
    assert.equal(await phone.evaluate(() => window.copied),unsent)
    assert.equal(await message(phone).inputValue(),'')
    assert(!JSON.stringify((await state(cancel.conversation_id)).runs).includes(unsent))
    await phone.reload()
    await receipt(phone).getByText('Interrupted').waitFor()
    assert.equal(await button(phone,'Copy unsent reply').count(),0)
    const beforeExpiry = posts.length
    const expired = await start(ask + ' and a date range for a moment.')
    await phone.goto(chat(expired))
    await receipt(phone).getByText('Expired').waitFor()
    await phone.getByText(/Sending starts a new paid Ask turn/).waitFor()
    assert(await answer.isHidden())
    for (const text of [first, second, 'Summary first', 'Full details', 'Last week', 'Last month']) {
      assert((await receipt(phone).innerText()).includes(text))
    }
    await check.tap()
    await panel.getByText(first).waitFor()
    await button(panel,'Set aside').waitFor()
    assert.equal(await panel.getByRole('timer').count(),0)
    await button(panel,'Reply in chat').tap()
    assert.equal(await message(phone).inputValue(),'')
    assert.equal(posts.length,beforeExpiry)
    console.log('✓ Skip, cancel and terminal fallback retain the complete expired batch without another assignment')

    const feature = await api('projects/' + project + '/features', {
      title:'Reconcile quarterly invoice totals across all business units, tax rates, currencies and regional reporting groups',
      status:'next', criteria:'All totals include tax.',
    })
    const build = await start(ask + ' for invoices. Include both net and gross balances in all regional totals. REV_REPAIR', {
      kind:'build', feature_id:feature.id, selection:{provider:'codex',workload:'medium'},
      reviewer:{provider:'claude',workload:'medium',model:'sonnet'}, repairs:1,
    })
    await button(page,'Sprints').click()
    const mini = page.locator('.board article').filter({ hasText:'for invoices' })
    await mini.getByLabel('Waiting for your answer').waitFor()
    await mini.locator('.bar.paused').waitFor()
    assert(await button(mini,'Steer DEV').isHidden())
    await button(mini,'Review run').click()
    await button(page,'Answer in chat').click()
    const [active] = (await state(build.conversation_id)).runs
    assert.equal(active.delivery.rounds.length,0)
    await phone.goto(chat(build))
    await phone.locator('.chatbar').getByText(/Mini-sprint #1 · Choose a report layout/).waitFor()
    await phone.locator('.feature').getByText('Feature #' + feature.number + ' · ' + feature.title).waitFor()
    await own(phone).fill('Local draft')
    await keyboard(own(phone))
    await card(page).getByRole('radio').first().check()
    await button(page,'Answer').click()
    await receipt(page).getByText('Sent to Codex').waitFor()
    await card(page).waitFor({timeout:15000})
    assert(await button(page,'Answer').isDisabled())
    const literal = 'Keep <summary> and [dates](?tab=docs) as text.'
    await own(page).fill(literal)
    await button(page,'Answer').click()
    const repair = receipt(page).filter({hasText:'Repair 1'})
    await repair.getByText(literal).waitFor()
    assert.equal(await repair.locator('a, summary').count(),0)
    await button(page,'Review changes').waitFor({timeout:15000})
    const [result] = (await state(build.conversation_id)).runs
    assert.equal(result.id,build.id)
    assert.equal(result.status,'verified')
    assert.deepEqual(result.delivery.rounds.map(r => r.check),['passed','passed'])
    assert.deepEqual(result.questions.map(q => q.stage),['development','repair'])
    assert.equal(posts.length,beforeExpiry + 2)
    assert.deepEqual(posts.slice(-2).map(p => p.path),result.questions.map(q => '/api/runs/' + build.id + '/questions/' + q.id))
    console.log('✓ Mini-sprint, paused progress, Review, repair, escaped text and two passing checks on one run')
    const multi = await start('Choose report sections for the quarterly review.', {
      selection:{provider:'claude',workload:'question',model:'sonnet'},
    })
    await phone.goto(chat(multi))
    const choices = card(phone).getByRole('checkbox')
    await choices.nth(0).tap()
    await choices.nth(1).tap()
    await own(phone).fill('Next steps')
    assert.equal(await card(phone).getByRole('checkbox',{checked:true}).count(),2)
    await fits(phone,680)
    await snap('question-multiple-small')
    await phone.setViewportSize({width:390,height:844})
    await theme(phone,'Dark')
    await snap('question-multiple')
    await answer.tap()
    await receipt(phone).getByText('Sent to Claude Code').waitFor()
    assert.deepEqual(posts.at(-1).data.answers,[{choices:[0,1],text:'Next steps'}])
    assert.match(await receipt(phone).innerText(),/Overview.*Trends.*Next steps/s)
    await phone.getByRole('log').locator('.status.complete').waitFor()
    assert.equal((await state(multi.conversation_id)).runs.length,1)
    console.log('✓ Claude Code multiple selections and a custom reply from a phone')
    assert.deepEqual(issues,[])
  } finally { await phone.close() }
}
