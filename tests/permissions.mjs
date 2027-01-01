// Run through integration.py --permissions: the Commands control in project
// settings, the global default in Global settings → Defaults, and the mode on a run.
import { strict as assert } from 'node:assert'
import { until } from './page.mjs'

export async function permissions(page, url, { project, conversation, waiting, stopped }) {
  const dir = process.env.SF_SCREENSHOTS
  const capture = async (locator, name) => {
    if (dir) await locator.screenshot({ path: dir + '/permissions-' + name + '.png', animations: 'disabled' })
  }
  const theme = async value => {
    assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
    await page.reload()
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
  }
  const state = async () => (await (await page.request.get(url + '/api/state?project=' + project)).json())
  const mine = async () => (await state()).projects.find(p => p.id === project)
  // Asked from here: waitForFunction takes an async check's promise for a yes.
  const saved = mode => until(async () => (await state()).commands_default === mode, 'the global default to become ' + mode)
  const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
  const stored = mode => until(async () => (await mine()).commands === mode, 'the project to store ' + mode)

  // Project settings: two choices, following the global default until one is chosen.
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(url + '/?tab=settings&project=' + project)
  await theme('Light')
  const control = page.getByRole('group', { name: 'Commands' })
  const field = page.locator('.field').filter({ has: control })
  await control.waitFor()
  assert.deepEqual(await control.getByRole('button').allTextContents(), ['Approve for me', 'Full access'])
  const follow = field.getByRole('button', { name: 'Use global default', exact: true })
  // The suite chose Approve for me for all projects, so it says Global.
  await field.getByText('Global', { exact: true }).waitFor()
  assert.equal(await follow.count(), 0)
  assert.equal(await button('Approve for me', control).getAttribute('aria-pressed'), 'true')
  await field.getByText('Agents run commands themselves. Risky ones come to you in Check in.').waitFor()
  await capture(field, 'project-light')
  // The click stores it; a name still being typed waits for Save changes.
  const name = page.getByRole('textbox', { name: 'Project name', exact: true })
  const before = (await mine()).name
  await name.fill(before + ' draft')
  // Saved elsewhere meanwhile: the field nobody typed in follows, the name stays as typed.
  const check = page.getByLabel('Verification command', { exact: true })
  const verify = await check.inputValue()
  const elsewhere = async value => {
    const saved = await mine()
    const response = await page.request.post(new URL(page.url()).origin + '/api/projects/' + saved.id, { data: {
      name: saved.name, verify: value, mode: saved.mode, environment_revision: saved.environment_revision, target_id: saved.machine_id } })
    assert(response.ok(), await response.text())
    await page.waitForFunction(text => document.querySelector('textarea[aria-label="Verification command"]').value === text, value)
  }
  await elsewhere('true # elsewhere')
  assert.equal(await name.inputValue(), before + ' draft')
  await elsewhere(verify)
  await button('Full access', control).click()
  await field.getByText('Project', { exact: true }).waitFor()
  assert.equal(await button('Full access', control).getAttribute('aria-pressed'), 'true')
  await field.getByText('Agents run any command without asking. Credentials stay hidden.').waitFor()
  await stored('full')
  assert.equal((await mine()).name, before)
  assert.equal(await name.inputValue(), before + ' draft')
  assert(await button('Save changes').isEnabled())
  await page.reload()
  await field.getByText('Project', { exact: true }).waitFor()
  assert.equal(await button('Full access', control).getAttribute('aria-pressed'), 'true')
  assert(await button('Save changes').isDisabled())
  await capture(field, 'project-full-light')
  await theme('Dark')
  await control.waitFor()
  await capture(field, 'project-full-dark')
  await page.setViewportSize({ width: 390, height: 844 })
  await field.scrollIntoViewIfNeeded()
  const overflow = await field.locator('*').evaluateAll(rows =>
    rows.filter(el => el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX === 'visible').map(el => el.className))
  assert.deepEqual(overflow, [])
  await capture(field, 'project-full-phone')
  await follow.click()
  await stored(null)
  await field.getByText('Global', { exact: true }).waitFor()

  // Global settings → Defaults: the owner sets the global default; projects follow it.
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(url + '/?project=' + project + '&global=defaults')
  const card = page.getByRole('region', { name: 'Commands' })
  await card.waitFor()
  await button('Full access', card).click()
  await card.getByText('Agents run any command without asking. Credentials stay hidden. Projects use this unless they choose.').waitFor()
  await saved('full')
  await capture(card, 'global-dark')
  await theme('Light')
  await card.waitFor()
  await capture(card, 'global-light')
  await button('Approve for me', card).click()
  await saved('approve')
  await page.setViewportSize({ width: 390, height: 844 })
  await card.scrollIntoViewIfNeeded()
  await capture(card, 'global-phone')

  // The run detail names the mode next to the model, and why when YOLO forced it.
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(url + '/?project=' + project + '&conversation=' + conversation)
  const summary = page.getByRole('group', { name: 'Model, history and skills' }).or(page.locator('summary[aria-label="Model, history and skills"]')).last()
  await summary.waitFor()
  assert.match(await summary.innerText(), /Full access · YOLO sprint/)
  await capture(summary, 'run-light')
  // Check in: a command stopped while the person was away, with Allow and Deny.
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(url + '/?project=' + project)
  const open = async () => {
    await button('Check in').click()
    const panel = page.getByRole('dialog', { name: 'Check in' })
    const stop = panel.locator('article.item').filter({ hasText: stopped })
    await stop.waitFor()
    return stop
  }
  let stop = await open()
  assert.deepEqual(await stop.locator('.actions button').allTextContents(), ['Allow', 'Deny', 'Always allow in this project', 'Open chat'])
  await capture(stop, 'checkin-light')
  await theme('Dark')
  stop = await open()
  await capture(stop, 'checkin-dark')
  await page.setViewportSize({ width: 390, height: 844 })
  await stop.scrollIntoViewIfNeeded()
  await capture(stop, 'checkin-phone')
  await button('Deny', stop).click()
  await stop.waitFor({ state: 'detached' })
  console.log('✓ Commands in project and Global settings, saved and followed; the run shows Full access · YOLO sprint')
}
