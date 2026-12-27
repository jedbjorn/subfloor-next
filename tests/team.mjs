// Run through integration.py --team: a Small team project with DEV 1 busy and DEV 2 queued.
import { strict as assert } from 'node:assert'

export async function team(page, url, { project, first, second, phase, a, b, c }) {
  const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
  const control = page.getByRole('group', { name: 'Project mode' })
  const field = page.locator('.field').filter({ has: control })
  const rail = page.locator('.rail')
  const capture = async (locator, name) => {
    if (process.env.SF_SCREENSHOTS)
      await locator.screenshot({ path: process.env.SF_SCREENSHOTS + '/team-' + name + '.png', animations: 'disabled' })
  }
  const theme = async value => {
    assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
    await page.reload()
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
  }
  const fits = async () => {
    const overflow = await page.locator('.rail, .rail button, form .field')
      .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
    assert.deepEqual(overflow, [])
  }
  const seat = (name, scope = rail) => scope.getByRole('button', { name: new RegExp('^' + name + '\\b') })
  const chat = id => url + '/?tab=chats&project=' + project + '&conversation=' + id
  const box = page.getByLabel('Message', { exact: true })
  const items = page.locator('.threads .item')
  const urlFor = id => page.waitForURL(u => u.searchParams.get('conversation') === id)
  const opened = []
  page.on('request', r => {
    if (r.method() === 'POST' && /\/(new-chat|runs|compact|reopen)$/.test(r.url())) opened.push(r.url())
  })
  if (phase === 'empty') {
    await page.goto(chat(a))
    await items.locator('.current').waitFor()
    await box.fill('Private answer draft')
    for (let i = 0; i < 2; i++) {
      await seat('PLN 2').press('Enter')
      await page.getByText('No chats with PLN 2 yet.').waitFor()
      assert.equal(await box.inputValue(), i ? 'Second agent draft' : '')
      if (!i) {
        await box.fill('Second agent draft')
        await page.locator('.composer input[type=file]').setInputFiles({
          name: 'only-two.txt', mimeType: 'text/plain', buffer: Buffer.from('local draft'),
        })
      }
      await page.getByText('only-two.txt').first().waitFor()
      await seat('PLN 1').click()
      await urlFor(a)
      assert.equal(await box.inputValue(), 'Private answer draft')
      assert.equal(await page.getByText('only-two.txt').count(), 0)
    }
    await page.goBack()
    await page.getByText('No chats with PLN 2 yet.').waitFor()
    assert.equal(await box.inputValue(), 'Second agent draft')
    await page.reload()
    await page.getByText('No chats with PLN 2 yet.').waitFor()

    // A disappeared seat stays its own draft key, even via browser
    // history while the other seat is the only one available.
    await page.goto(url + '/?tab=chats&project=' + project + '&draft=PLN&lane=1')
    await box.fill('Unsent first planner draft')
    await page.locator('.composer input[type=file]').setInputFiles({
      name: 'only-one.txt', mimeType: 'text/plain', buffer: Buffer.from('local draft'),
    })
    await seat('PLN 2').click()
    await box.fill('Unsent second planner draft')
    await page.goBack()
    await page.getByText('only-one.txt').first().waitFor()
    const mode = async mode => assert((await page.request.post(url + '/api/projects/' + project + '/team', { data: { mode } })).ok())
    await mode('small')
    await seat('PLN 2').waitFor({ state: 'hidden' })
    await page.goForward()
    await page.getByText(/This agent is unavailable/).waitFor()
    assert.equal(await box.inputValue(), 'Unsent second planner draft')
    assert.equal(await page.getByText('only-one.txt').count(), 0)
    await mode('large')
    await seat('PLN 2').waitFor()
    assert.equal(await box.inputValue(), 'Unsent second planner draft')
    await page.goBack()
    await page.getByText('only-one.txt').first().waitFor()
    assert.equal(await box.inputValue(), 'Unsent first planner draft')
    assert.deepEqual(opened, [])
    return
  }
  if (phase === 'busy') {
    await page.goto(chat(b))
    const header = page.locator('.chatbar .code')
    await seat('PLN 2').getByText('Working · 1 queued').waitFor()
    await seat('PLN 2').getByText('Long running Common phrase newer').waitFor()
    await rail.getByText('1/2 free').waitFor()
    assert.equal(await header.innerText(), 'PLN 2')
    await page.setViewportSize({ width: 320, height: 640 })
    const summary = page.locator('.agent-summary')
    await summary.getByText('Working · 1 queued').waitFor()
    await summary.getByText('1/2 free').waitFor()
    assert.equal(await header.innerText(), 'PLN 2')
    assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth))
    await summary.getByText('Long running Common phrase newer').click()
    await urlFor(c)
    await page.goBack()
    await urlFor(b)
    assert.deepEqual(opened, [])
    return
  }
  if (phase === 'history') {
    await page.goto(chat(a))
    await seat('PLN 2').click()
    await urlFor(b)
    await items.filter({ hasText: 'Common phrase newer' }).waitFor()
    assert.equal(await items.count(), 2)
    assert.equal(await rail.locator('.seat[aria-pressed=true]').count(), 1)
    assert.notEqual(await seat('PLN 2').evaluate(el => getComputedStyle(el).boxShadow), 'none')
    const search = page.getByRole('searchbox', { name: 'Search chats' })
    await search.fill('Common phrase')
    assert.equal(await items.count(), 2)
    assert.equal(await page.locator('.history .pane-bar small').innerText(), '2')
    await search.fill('newer')
    assert.equal(await items.count(), 1)
    await urlFor(b)
    await box.fill('Draft for the older chat')
    await items.first().click()
    await urlFor(c)
    await items.filter({ hasText: 'newer' }).locator('.current').waitFor()
    assert.equal(await box.inputValue(), '')
    await page.goBack()
    await urlFor(b)
    await items.filter({ hasText: 'older' }).locator('.current').waitFor()
    assert.equal(await box.inputValue(), 'Draft for the older chat')
    // A second foreground link wins Current. A background refresh must
    // neither navigate the first window nor take the marker back.
    const other = await page.context().browser().newPage()
    try {
      await other.goto(chat(c))
      await items.filter({ hasText: 'newer' }).locator('.current').waitFor()
      await urlFor(b)
      assert.equal(await box.inputValue(), 'Draft for the older chat')
    } finally { await other.close() }
    await seat('PLN 1').click()
    await urlFor(a)
    await items.filter({ hasText: 'Common phrase one' }).getByText('Closed').waitFor()
    assert.equal(await items.count(), 1)
    await seat('PLN 2').click()
    await urlFor(c)
    await page.reload()
    await items.filter({ hasText: 'newer' }).locator('.current').waitFor()
    await rail.getByRole('button', { name: /PLN.*Unnumbered/ }).click()
    await page.locator('.chatbar h3').getByText('Unnumbered planner').waitFor()
    await page.setViewportSize({ width: 390, height: 844 })
    await button('Back to chats').click()
    const mobile = page.getByLabel('Filter by role')
    await seat('PLN 2', mobile).click()
    await items.filter({ hasText: 'older' }).waitFor()
    assert.equal(await items.count(), 2)
    await items.filter({ hasText: 'older' }).click()
    await urlFor(b)
    assert.equal(await page.locator('.chatbar .code').innerText(), 'PLN 2')
    assert.equal(await box.inputValue(), '')
    assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth))
    assert.deepEqual(opened, [])
    return
  }
  const settings = url + '/?tab=settings&project=' + project
  const notice = 'DEV 2 finishes its work, then closes. Chats stay.'
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(settings)
  await theme('Light')

  // One three-way choice, each with its seats beside it.
  await control.waitFor()
  assert.deepEqual(await control.getByRole('button').allTextContents(), ['Solo', 'Small team', 'Large team'])
  assert.equal(await button('Small team', control).getAttribute('aria-pressed'), 'true')
  assert.deepEqual(await field.locator('.seats small').allTextContents(),
    ['1 PLN · 1 DEV · 1 REV', '1 PLN · 2 DEV · 1 REV', '2 PLN · 4 DEV · 3 REV'])
  await button('Large team', control).click()
  assert.equal(await field.getByRole('status').count(), 0)
  // A smaller team says what drains and lets running work finish.
  await button('Solo', control).click()
  await field.getByRole('status').filter({ hasText: notice }).waitFor()
  await fits()
  await capture(field, 'mode-light')
  await theme('Dark')
  await button('Solo', control).click()
  await field.getByText(notice).waitFor()
  await capture(field, 'mode-dark')
  await button('Save changes').click()
  await page.getByText('Saved', { exact: true }).waitFor()

  // The roster lists the role's seats under it; DEV 2 is draining. Chats name their seat.
  await page.goto(url + '/?project=' + project + '&conversation=' + second)
  const draining = rail.locator('.seat.draining')
  await draining.filter({ hasText: 'DEV 2' }).waitFor()
  assert.equal(await draining.count(), 1)
  for (const role of ['Planners', 'Developers', 'Reviewers']) {
    await rail.getByRole('heading', { name: role }).waitFor()
  }
  await draining.getByText(/Draining/).waitFor()
  await draining.getByText('Long running import check').waitFor()
  await seat('DEV 1').getByText('Working', { exact: true }).waitFor()
  await seat('PLN 1').getByText('Available', { exact: true }).waitFor()
  await seat('DEV 1').getByText('Long running export check').waitFor()
  await rail.getByRole('heading', { name: 'Developers' }).getByText('0/1 free', { exact: true }).waitFor()
  await seat('PLN 1').waitFor()
  await seat('REV 1').waitFor()
  assert.equal(await button('New chat').isDisabled(), true)
  assert.equal(await page.locator('.chatbar .code').innerText(), 'DEV 2')
  await items.filter({ hasText: 'Long running import check' }).locator('.code', { hasText: 'DEV 2' }).waitFor()
  assert.equal(await items.filter({ hasText: 'Long running export check' }).count(), 0)
  assert.equal(await button('PLN', rail).count(), 0)
  await fits()
  await capture(page.locator('aside.sidebar'), 'roster-dark')
  await theme('Light')
  await draining.waitFor()
  await capture(page.locator('aside.sidebar'), 'roster-light')
  // A seat opens its latest chat.
  await seat('DEV 1').click()
  await page.waitForURL(u => u.searchParams.get('conversation') === first)
  assert.equal(await page.locator('.chatbar .code').innerText(), 'DEV 1')
  assert.match(await rail.locator('.mode').innerText(), /^solo$/i)
  console.log('✓ Three modes with their seats, a drain notice, the roster with a draining seat and DEV 1 / DEV 2 chats')
}
