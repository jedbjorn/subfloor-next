import { strict as assert } from 'node:assert'
import { keepUsual, pickPreset } from './model_field.mjs'
import { moreOptions } from './launch_options.mjs'

export async function retries(page, url, project) {
  const projectPath = url + '/api/projects/' + project
  const button = name => page.getByRole('button', { name, exact: true })
  const prompt = page.getByLabel('Message', { exact: true })
  const dialog = page.getByRole('dialog')
  const transcript = page.getByRole('log', { name: 'Conversation' })
  const state = async (cid = '') => (await page.request.get(url + '/api/state?project=' + project +
    (cid ? '&conversation=' + cid : ''))).json()
  const posts = []
  let muted = false
  await page.routeWebSocket(/\/api\/events(?:\?|$)/, socket => {
    const host = socket.connectToServer()
    host.onMessage(data => { if (!muted) socket.send(data) })
  })
  const resume = async () => {
    muted = false
    await page.evaluate(() => window.dispatchEvent(new Event('online')))
  }
  // "lost" sends the POST and drops the committed response. "offline"
  // never reaches the host. Suppress socket updates to exercise actual replay.
  const intercept = async (...failures) => {
    muted = true
    posts.length = 0
    await page.route(projectPath + '/runs', async route => {
      const failure = failures[posts.length]
      const entry = { body: route.request().postDataJSON() }
      posts.push(entry)
      if (failure === 'offline') return route.abort('connectionreset')
      const response = await route.fetch()
      entry.result = await response.json()
      if (failure === 'lost') return route.abort('connectionreset')
      await route.fulfill({ response })
    }, { times: failures.length })
  }
  const same = () => {
    assert.match(posts[0].body.request_id, /^[0-9a-f-]{36}$/)
    assert.deepEqual(posts[1], posts[0])
    assert(posts[0].result.id)
    return posts[0].result
  }
  const send = async text => {
    await prompt.fill(text)
    await button('Send message').click()
  }
  const sprint = dialog.getByRole('button', { name: 'Start sprint', exact: true })
  const start = async scope => {
    await button('Start sprint').click()
    await page.getByPlaceholder('What should change?').fill(scope)
    await page.getByPlaceholder('How will you know it works?').fill('Two plus three is five')
    await sprint.click()
  }
  await page.goto(url + '/?project=' + project + '&draft=DEV')
  await prompt.waitFor()
  const initial = 'Recover a new chat after commit'
  await intercept('lost', 'ok')
  await send(initial)
  await transcript.getByText(initial, { exact: true }).waitFor()
  const original = same()
  assert.equal((await state()).conversations.filter(t => t.title === initial).length, 1)
  await resume()
  await transcript.locator('.markdown').waitFor()

  // A genuinely fresh submission with identical text gets its own run.
  await button('New chat').click()
  await keepUsual(page)
  await intercept('lost', 'ok')
  await send(initial)
  await transcript.getByText(initial, { exact: true }).waitFor()
  const next = same()
  assert.notEqual(next.conversation_id, original.conversation_id)
  await resume()
  await transcript.locator('.markdown').waitFor()

  // Both POST responses lost and a delayed state read. New edits survive
  // receipt reconciliation and still require an explicit retarget.
  const snapshot = await state(next.conversation_id)
  await page.route('**/api/state?*', route => route.fulfill({ json: snapshot }))
  await intercept('lost', 'lost')
  await send('Long running follow-up with a lost receipt')
  await button('Retry original request').waitFor()
  const followup = same()
  assert.equal(followup.conversation_id, next.conversation_id)
  await page.setViewportSize({ width: 320, height: 680 })
  await prompt.fill('A new unsent edit')
  assert(await button('Retry original request').isDisabled())
  assert(await page.locator('.composer .alert').evaluate(el => el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight))
  await page.setViewportSize({ width: 1366, height: 850 })
  await page.unroute('**/api/state?*')
  await resume()
  await button('Use for this turn').waitFor()
  assert.equal(await prompt.inputValue(), 'A new unsent edit')
  assert(await button('Steer agent').isDisabled())
  assert.equal((await state(next.conversation_id)).runs.length, 2)
  await page.request.post(url + '/api/runs/' + followup.id + '/cancel', { data: {} })
  await button('Use as next message').waitFor()
  assert(await button('Send message').isDisabled())
  console.log('✓ Dropped new and active chat responses, deliberate fresh chat, late receipt and edited stale draft')

  // Keep the accepted conversation out of view until an explicit retry.
  await button('New chat').click()
  await page.getByRole('dialog', { name: 'Choose lead model' }).getByRole('button', { name: 'Ask a question', exact: true }).click()
  const before = await state()
  await page.route('**/api/state?*', route => route.fulfill({ json: before }))
  await intercept('lost', 'offline', 'ok')
  await send('Recover the original workload')
  await button('Retry original request').waitFor()
  await button('Build').click()
  await pickPreset(page, 'medium')
  assert(await button('Send message').isDisabled())
  await page.getByRole('alert').getByText(/ask · DEV · Ask a question/).waitFor()
  await page.unroute('**/api/state?*')
  await button('Retry original request').click()
  await transcript.getByText('Recover the original workload', { exact: true }).waitFor()
  assert.deepEqual(posts[2], posts[0])
  await resume()
  await transcript.locator('.markdown').waitFor()

  await button('Sprints').click()
  await intercept('lost', 'ok')
  await start('Recover one reviewed sprint')
  await dialog.waitFor({ state: 'hidden' })
  const reviewed = same()
  assert(posts[0].body.reviewer && posts[0].body.planner)
  assert.equal(posts[0].body.repairs, 1)
  await resume()
  const card = page.locator('.board article').filter({ hasText: 'Recover one reviewed sprint' })
  await card.locator('.status').and(page.getByLabel(/sprint concluded/i)).waitFor({ timeout: 20000 })
  assert.equal((await state()).sprints.filter(s => s.id === reviewed.id || s.prompt.startsWith('Recover one reviewed sprint')).length, 1)

  await intercept('offline', 'offline')
  await start('Adjust options while offline')
  await button('Retry original request').waitFor()
  assert.deepEqual(posts[0].body, posts[1].body)
  const originalKey = posts[0].body.request_id
  await moreOptions(dialog)
  await dialog.getByRole('checkbox', { name: /Independent review/ }).uncheck()
  await button('Choose DEV model').click()
  await dialog.getByRole('combobox', { name: 'Provider' }).selectOption('claude')
  await button('Use this model').click()
  assert(await sprint.isDisabled())
  await dialog.getByRole('alert').getByText(/Independent review with REV/).waitFor()
  await button('Discard retry').click()
  await intercept('ok')
  await sprint.click()
  await dialog.waitFor({ state: 'hidden' })
  assert.notEqual(posts[0].body.request_id, originalKey)
  assert.equal(posts[0].body.selection.provider, 'claude')
  assert.equal(posts[0].body.reviewer, undefined)
  assert.equal(posts[0].body.planner, undefined)
  assert.equal(posts[0].body.repairs, undefined)
  await resume()
  await page.locator('.board article').filter({ hasText: 'Adjust options while offline' })
    .getByLabel('Check passed', { exact: true }).waitFor({ timeout: 20000 })
  console.log('✓ Lost reviewed sprint response, explicit retry settings, fresh provider and review choice after disconnect')
}
