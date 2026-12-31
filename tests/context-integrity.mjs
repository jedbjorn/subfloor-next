import { strict as assert } from 'node:assert'

export async function contextIntegrity(browser, page, url, fixture) {
  const { project, conversation, review, outputs, feature, winner, wrong } = fixture
  const chat = url + '/?tab=chats&project=' + project + '&conversation=' + conversation
  const button = name => page.getByRole('button', { name, exact: true })
  const image = () => page.waitForFunction(() => document.querySelector('dialog img')?.naturalWidth === 1)
  await page.setViewportSize({ width: 390, height: 844 })
  const pages = []
  const entries = []
  const current = url + '/api/conversations/' + conversation + '/current'
  page.on('request', req => {
    if (req.url().includes('/turns?before=')) pages.push(req.url())
    if (new URL(req.url()).pathname.endsWith('/current')) entries.push(req.url())
  })
  // Each navigation starts from a fresh document without cached transcript pages.
  await page.goto(chat + '&output=' + outputs.image)
  await image()
  await button('Close').click()
  await page.getByText('History 105', { exact: true }).waitFor()
  assert.equal(await page.locator('.chatbar h3').innerText(), 'Historical arithmetic candidate')
  assert.equal(await page.locator('.messages .prompt').count(), 50)
  // Markdown opens in MD Converter, where a link to a sibling output is a button.
  const report = page.frameLocator('dialog iframe[title="MD Converter"]').getByRole('button', { name: 'Open image' })
  await page.goto(chat + '&output=' + outputs.markdown)
  await report.click()
  await image()
  await button('Close').click()
  await report.waitFor()
  await page.goto(chat + '&output=' + outputs.video)
  await page.getByText('This output has expired.').waitFor()
  await page.goto(chat.replace(conversation, wrong) + '&output=' + outputs.image)
  await page.getByRole('alert').filter({ hasText: 'unavailable' }).waitFor()
  assert.equal(await page.getByLabel('Message', { exact: true }).count(), 0)
  await button('All projects').click()
  await page.getByLabel('Filter by role').waitFor()

  // A stale or inaccessible bookmark cannot trap the operator outside
  // account settings. The rejected selectors must not be used on return.
  await page.goto(chat.replace(conversation, wrong) + '&output=' + outputs.image)
  await page.getByRole('alert').filter({ hasText: 'unavailable' }).waitFor()
  await page.locator('#workspace-home').click()
  await button('Global settings').click()
  await page.locator('.history-settings').getByText(/up to 256 KB/).waitFor()
  assert(!page.url().includes(wrong) && !page.url().includes(outputs.image))
  await button('Back to project').click()
  await page.getByLabel('Filter by role').waitFor()

  await page.goto(chat + '&review=' + review)
  await page.locator('.patch').getByText(/return a \+ b/).waitFor()
  assert.equal(await page.getByLabel('Select run').inputValue(), review)
  assert.equal(await page.getByText('Download patch').getAttribute('href'), '/api/runs/' + review + '/patch')
  assert.equal(pages.length, 0)
  // Resolving a review or output to this old chat must not change Current.
  assert.deepEqual(entries, [])
  const entered = page.waitForResponse(r => r.url() === current && r.request().method() === 'POST')
  await button('Chat').click()
  assert((await entered).ok())
  const message = page.getByLabel('Message', { exact: true })
  await message.fill('Continue in the historical chat')
  await button('Load older turns').click()
  await page.getByText('History 6', { exact: true }).waitFor()
  await button('Load older turns').click()
  await page.getByText('Start of conversation').waitFor()
  assert.equal(await page.locator('.messages .prompt').count(), 106)
  assert.equal(await message.inputValue(), 'Continue in the historical chat')
  assert.equal(pages.length, 2)
  await button('Review changes').click()
  // The review component mounts asynchronously. Check the selected
  // historical run before counting the options in its picker.
  assert.equal(await page.getByLabel('Select run').inputValue(), review)
  assert.equal(await page.getByLabel('Select run').locator('option').count(), 1)
  assert.deepEqual(entries, [current])
  await button('Chat').click()
  assert.equal(await message.inputValue(), 'Continue in the historical chat')
  console.log('✓ Fresh phone image, Markdown sibling, expiry, link denial, candidate review, paging and draft preservation')

  await page.setViewportSize({ width: 1366, height: 850 })
  // Preview another chat's run from Sprints, then leave via the tabs.
  // The run owner must not leak into the board URL or replace the draft.
  await page.goto(chat.replace(conversation, wrong))
  await message.fill('Return to this draft after review')
  await button('Sprints').click()
  await page.locator('[data-work="' + review + '"] .card').click()
  await page.getByLabel('Select run').waitFor()
  assert.equal(new URL(page.url()).searchParams.get('conversation'), conversation)
  entries.length = 0
  await button('Sprints').click()
  assert.equal(new URL(page.url()).searchParams.get('conversation'), wrong)
  await button('Chats').click()
  assert.equal(await message.inputValue(), 'Return to this draft after review')
  await page.reload()
  await message.waitFor()
  assert.equal(new URL(page.url()).searchParams.get('conversation'), wrong)
  assert.deepEqual(entries, [])
  const board = url + '/?tab=roadmap&project=' + project + '&feature=' + feature
  const decisions = url + '/?tab=decisions&project=' + project
  const dialog = page.locator('dialog[open]').last()
  await page.goto(board)
  await button('Edit feature').click()
  // Keep the editor open while another admin publishes the replacement.
  const second = await browser.newPage()
  second.setDefaultTimeout(7500)
  try {
    // A proposal only comes from an import, and is accepted there.
    await second.goto(decisions + '&filter=imported')
    const record = name => second.locator('article.record').filter({ hasText: name })
    const selected = record('Selected Unicode proposal')
    await selected.getByRole('checkbox').check()
    await second.getByRole('button', { name: 'Accept 1', exact: true }).click()
    await second.getByRole('dialog').getByRole('button', { name: 'Accept 1', exact: true }).click()
    await second.getByLabel('Decision status').selectOption('')
    await selected.getByText('Active').waitFor()
    assert.equal(await record('Competing Unicode proposal').count(), 0)
    await dialog.getByRole('button', { name: 'Save changes' }).click()
    await dialog.getByRole('alert').filter({ hasText: 'Reopen' }).waitFor()
    await page.goto(board)
    await dialog.getByRole('button', { name: 'View decisions · 1' }).waitFor()
    const before = await (await page.request.get(url + '/api/projects/' + project + '/plan')).json()
    assert.deepEqual(before.features.find(f => f.id === feature).decisions, [winner])
    // Its owner retires it: out of force at once, on every open page.
    const entry = url + '/api/entries/' + winner
    const { revision } = (await (await second.request.get(entry)).json()).entry
    assert((await second.request.post(entry + '/retire', { data: { revision } })).ok())
    await selected.waitFor({ state: 'detached' })
    await dialog.getByRole('button', { name: 'View decisions · 1' }).waitFor({ state: 'detached' })
    const plan = await (await page.request.get(url + '/api/projects/' + project + '/plan')).json()
    assert(!plan.features.find(f => f.id === feature).decisions.includes(winner))
  } finally { await second.close() }
  console.log('✓ Two browser tabs observe replacement, obsolete proposal removal, stale editor rejection and live feature refresh on Retire')

  // One person's agents can save in bursts. An open screen shows the end of
  // it without reloading for every save.
  await page.goto(url + '/?tab=flags&project=' + project)
  const raise = async title => {
    const saved = await page.request.post(url + '/api/projects/' + project + '/flags', { data: { title, body: '', next_up: 'you' } })
    assert(saved.ok(), await saved.text())
  }
  await raise('Burst 0')
  await page.getByText('Burst 0', { exact: false }).first().waitFor()
  await page.waitForTimeout(1500)
  let reads = 0
  page.on('request', req => { if (req.url().includes('/api/state')) reads++ })
  const started = Date.now()
  for (let n = 1; n <= 30; n++) await raise('Burst ' + n)
  const burst = Date.now() - started
  await page.getByText('Burst 30', { exact: false }).first().waitFor()
  assert(reads <= 3 + burst / 1000, `${reads} reads for 30 saves in ${burst} ms`)
  console.log(`✓ 30 saves in ${burst} ms reach an open screen in ${reads} reads`)
}
