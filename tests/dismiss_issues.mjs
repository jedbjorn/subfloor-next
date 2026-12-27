import { strict as assert } from 'node:assert'

export async function dismissIssues(page, browser, url, { project }, shot) {
  const panel = on => on.getByRole('dialog', { name: 'Check in' })
  const recent = on => panel(on).getByRole('region', { name: 'Recent issues' })
  const card = (title, on = page) => recent(on).getByRole('article').filter({ hasText: title })
  const total = () => recent(page).locator('h3 .mono').innerText()
  const open = async (on = page) => {
    await on.getByRole('button', { name: 'Check in', exact: true }).click()
    await recent(on).waitFor()
  }
  const gone = async (title, left) => {
    await card(title).waitFor({ state: 'detached' })
    assert.equal(await total(), String(left), title)
  }
  const reload = async () => {
    await page.reload()
    await open()
  }
  const theme = async (on, name) => {
    assert((await on.request.post(url + '/api/preferences', { data: { theme: name } })).ok())
    await on.waitForFunction(t => document.documentElement.dataset.theme === t &&
      !document.getAnimations().some(a => a instanceof CSSTransition), name)
  }
  const titles = ['Export totals', 'Print layout', 'Tax rounding', 'Add a test machine']

  // The fixture creates the failures together. Whichever chat would be
  // selected on a tie, start elsewhere and verify the exact destination.
  const index = await (await page.request.get(url + '/api/state?project=' + project)).json()
  const initial = index.conversations.find(chat => chat.title === 'Export totals')
  const target = index.conversations.find(chat => chat.title === 'Tax rounding')
  assert(initial && target && initial.id !== target.id)
  await page.goto(url + '/?project=' + project + '&conversation=' + initial.id)
  await open()
  for (const title of titles) await card(title).waitFor()
  assert.equal(await total(), '4')
  const phone = await browser.newPage({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
  await phone.goto(url + '/?project=' + project)
  await open(phone)
  await page.setViewportSize({ width: 1920, height: 1080 })
  for (const name of ['Dark', 'Light']) {
    for (const [on, width] of [[page, 1920], [phone, 390]]) {
      await theme(on, name)
      // The box stands left of the name, where the icon was.
      const [box, label] = await Promise.all([card(titles[0], on).getByRole('checkbox').boundingBox(),
        card(titles[0], on).locator('strong').boundingBox()])
      assert(box.x + box.width <= label.x && Math.abs(box.y + box.height / 2 - label.y - label.height / 2) < 4, 'box beside the name')
      await shot('dismiss-' + width + '-' + name, on)
    }
  }
  await phone.close()

  const address = page.url()
  const questions = () => panel(page).getByRole('region', { name: 'Questions for you' }).getByRole('checkbox').count()
  assert.equal(await questions(), 0)
  // A card goes before the server has heard of it, so a list from before can still arrive.
  // Hold the save, and one list on its way, to make that order certain.
  await page.evaluate(() => {
    const real = window.fetch
    window.fetch = async (path, options) => {
      if (path.endsWith('/set-aside')) {
        await new Promise(resolve => { window.save = resolve })
        window.fetch = real
        return real(path, options)
      }
      if (path !== '/api/check-in') return real(path, options)
      const data = await (await real(path, options)).json()
      if (!window.deliver) await new Promise(resolve => { window.deliver = resolve })
      return { ok: true, json: async () => {
        if (!options.signal.aborted) window.listed = data.totals.recent
        return data
      } }
    }
  })
  const refresh = panel(page).getByRole('button', { name: 'Refresh check-in' })
  const stays = async why => {
    await page.evaluate(() => new Promise(requestAnimationFrame))
    assert.equal(await card('Export totals').count(), 0, why + ' brought the card back')
    assert.equal(await total(), '3', why + ' brought the count back')
  }
  await refresh.click()
  await page.waitForFunction(() => window.deliver)
  await card('Export totals').getByRole('checkbox').click()
  await gone('Export totals', 3)
  await page.evaluate(() => window.deliver())
  await stays('a list that was on its way')
  await page.evaluate(() => { window.listed = undefined })
  await refresh.click()
  await page.waitForFunction(() => window.listed === 4)
  await stays('a list answered before the save')
  // A reload would cut off a save still on its way, so each is seen to be answered first.
  const saving = () => page.waitForResponse(r => r.url().endsWith('/set-aside') && r.ok())
  let saved = saving()
  await page.evaluate(() => window.save())
  await saved
  saved = saving()
  await card('Print layout').locator('strong').click()
  await gone('Print layout', 2)
  assert(await panel(page).isVisible())
  assert.equal(page.url(), address)
  await saved
  await reload()
  assert.equal(await total(), '2')
  for (const title of titles.slice(0, 2)) assert.equal(await card(title).count(), 0)
  console.log('✓ Checking the box or clicking the name dismisses a recent issue, also after a reload')

  saved = saving()
  await card('Tax rounding').getByRole('button', { name: 'Open chat' }).click()
  await panel(page).waitFor({ state: 'hidden' })
  await page.waitForURL(u => u.searchParams.get('conversation') === target.id)
  await page.getByRole('log', {name:'Conversation'}).getByText('Tax rounding', {exact:true}).waitFor()
  await open()
  await gone('Tax rounding', 1)
  await saved
  await reload()
  assert.equal(await card('Tax rounding').count(), 0)
  saved = saving()
  await card('Add a test machine').getByRole('checkbox', { name: 'Dismiss DevOps' }).press('Space')
  await gone('Add a test machine', 0)
  await saved
  await reload()
  await recent(page).getByText('No blocked or failed runs.').waitFor()
  console.log('✓ Opening an issue dismisses it; the keyboard does too')
}
