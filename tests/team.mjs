// Run through integration.py --team: a Small team project with DEV 1 busy and DEV 2 queued.
import { strict as assert } from 'node:assert'

export async function team(page, url, { project, first, second }) {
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
  const settings = url + '/?tab=settings&project=' + project
  const notice = 'DEV 2 finishes its work, then closes. Closes PLN 1. Chats stay.'
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(settings)
  await theme('Light')

  // One three-way choice, each with its seats beside it.
  await control.waitFor()
  assert.deepEqual(await control.getByRole('button').allTextContents(), ['Solo', 'Small team', 'Large team'])
  assert.equal(await button('Small team', control).getAttribute('aria-pressed'), 'true')
  assert.deepEqual(await field.locator('.seats small').allTextContents(),
    ['DEV · REV for Builds', '1 PLN · 2 DEV · 1 REV', '2 PLN · 4 DEV · 3 REV'])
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
  assert.deepEqual(await rail.locator('.seat .name').allTextContents(), ['DEV 1', 'DEV 2'])
  await rail.getByRole('img', { name: 'Draining' }).waitFor()
  assert.equal(await page.locator('.chatbar .code').innerText(), 'DEV 2')
  const items = page.locator('.threads .item')
  await items.filter({ hasText: 'Long running import check' }).locator('.code', { hasText: 'DEV 2' }).waitFor()
  await items.filter({ hasText: 'Long running export check' }).locator('.code', { hasText: 'DEV 1' }).waitFor()
  assert.equal(await button('PLN', rail).count(), 0)
  await fits()
  await capture(page.locator('aside.sidebar'), 'roster-dark')
  await theme('Light')
  await draining.waitFor()
  await capture(page.locator('aside.sidebar'), 'roster-light')
  // A seat opens its latest chat.
  await rail.locator('.seat').filter({ hasText: 'DEV 1' }).click()
  await page.waitForURL(u => u.searchParams.get('conversation') === first)
  assert.equal(await page.locator('.chatbar .code').innerText(), 'DEV 1')
  assert.match(await rail.locator('.mode').innerText(), /^solo$/i)
  console.log('✓ Three modes with their seats, a drain notice, the roster with a draining seat and DEV 1 / DEV 2 chats')
}
