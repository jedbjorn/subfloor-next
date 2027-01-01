// Global settings → Defaults, and what a project shows of it
// (integration.py --global-defaults).
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { dirname } from 'node:path'
import { pickModel } from './model_field.mjs'
import { settled, until } from './page.mjs'

export async function globalDefaults(page, browser, url, { project, other }, shot) {
  const button = (name, root = page) => root.getByRole('button', { name, exact: true })
  const region = (name, root = page) => root.getByRole('region', { name, exact: true })
  const text = (value, root) => root.getByText(value, { exact: true })
  const dialog = page.getByRole('dialog')
  const closed = () => dialog.waitFor({ state: 'detached' })
  const at = (query, id = project) => page.goto(url + '/?project=' + id + query)
  const state = async (id = project) => (await page.request.get(url + '/api/state?project=' + id)).json()
  async function post(path, data) {
    const response = await page.request.post(url + '/api/' + path, { data })
    assert(response.ok(), await response.text())
  }
  // Every screen at both widths, light and dark, with nothing cut off sideways.
  async function looks(name, open) {
    for (const theme of ['Dark', 'Light']) {
      await post('preferences', { theme })
      for (const [width, height] of [[1920, 1080], [640, 900]]) {
        await page.setViewportSize({ width, height })
        await open()
        await page.waitForFunction(theme => document.documentElement.dataset.theme === theme, theme)
        await page.evaluate(() => document.fonts.ready)
        await settled(page)  // A dialog and a chosen switch fade in.
        const overflow = await page.locator('body, main, dialog, dialog .body, .fields, .panel, .roles')
          .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
        assert.deepEqual(overflow, [], name + ' ' + theme + ' ' + width)
        await controls(page)
        await shot(`global-defaults-${name}-${width}-${theme.toLowerCase()}`)
      }
    }
    await post('preferences', { theme: 'Dark' })
    await page.setViewportSize({ width: 1366, height: 850 })
    await open()
  }
  const models = region('Global model presets')
  const projectModels = region('Project model presets')
  const row = (role, root) => root.locator('.role').filter({ has: button('Edit ' + role + ' preset') })
  const section = name => dialog.locator('section').filter({ has: page.getByRole('group', { name, exact: true }) })
  const server = region('Server defaults')
  const commands = region('Commands')
  const rounds = dialog.getByLabel('Review rounds before asking', { exact: true })

  // ---- Nothing is set: the tab says Suggested everywhere.
  await at('&global=defaults&preset=medium')
  await button('Defaults').and(page.locator('[aria-pressed=true]')).waitFor()
  await text('Suggested', row('DEV', models)).waitFor()
  assert.equal(await button('Suggested presets').count(), 0)
  assert.equal(await text('Suggested', server).count(), 2)
  assert.equal(await server.getByRole('button', { name: 'Use suggested' }).count(), 0)
  await text('Suggested', commands).waitFor()

  // ---- A global model preset, without the follow option.
  await button('Edit DEV preset', models).click()
  assert.equal(await dialog.getByRole('checkbox', { name: /^Follow latest/ }).count(), 0)
  assert.equal(await button('Use suggested', dialog).count(), 0)
  await dialog.getByRole('combobox', { name: 'Provider', exact: true }).selectOption('claude')
  await pickModel(dialog, 'sonnet')
  await button('Save preset', dialog).click()
  await closed()
  await row('DEV', models).getByText('sonnet', { exact: true }).waitFor()
  await at('&global=defaults&preset=medium')  // A reload stays on the tab.
  await text('Global', row('DEV', models)).waitFor()

  // ---- Global delivery defaults.
  await button('Delivery defaults', models).click()
  await button('Quality', section('Quick fix')).click()
  await text('Global', section('Quick fix')).waitFor()
  await rounds.selectOption('3')
  await controls(page)
  assert.equal(await button('Use suggested', dialog).count(), 2)
  // Saved elsewhere while the dialog is open: what the person leaves alone stays as it is now.
  const global = async () => (await state()).global_delivery
  const { user } = await state()
  const seen = page.waitForResponse(r => r.url().includes('/api/state'))
  await post('defaults/delivery', { user, defaults: { big: { ...(await global()).big, review: true, repairs: 1, live_drive: false } } })
  await seen
  await page.waitForLoadState('networkidle')
  await button('Save defaults', dialog).click()
  await closed()
  assert.deepEqual([(await global()).quick.review, (await global()).big.review, (await global()).review_rounds], [true, true, 3])
  await post('defaults/delivery', { user, defaults: { quick: (await global()).quick, review_rounds: 3 } })

  // ---- The server owner's own.
  await server.getByRole('checkbox', { name: 'Open a draft PR before review' }).uncheck()
  await text('Global', server).waitFor()
  await button('Small team', server).click()
  await button('Use suggested', server).nth(1).waitFor()
  await button('Full access', commands).click()
  await text('Global', commands).waitFor()
  await button('Use suggested', commands).click()
  await text('Suggested', commands).waitFor()
  await looks('tab', async () => { await at('&global=defaults&preset=medium'); await button('Use suggested', server).first().waitFor() })
  await looks('tab-commands', async () => {
    await at('&global=defaults&preset=medium')
    await text('Suggested', commands).waitFor()
    await commands.scrollIntoViewIfNeeded()
  })
  await looks('tab-delivery', async () => {
    await at('&global=defaults&preset=medium')
    await button('Delivery defaults', models).click()
    await text('Global', section('Quick fix')).waitFor()
  })
  await page.keyboard.press('Escape')
  await closed()

  // ---- A project shows what it inherits, sets its own and gives it back.
  await at('&tab=settings&settings=presets&preset=quick')
  await text('Suggested', row('DEV', projectModels)).waitFor()
  await at('&tab=settings&settings=presets&preset=medium')
  await text('Global', row('DEV', projectModels)).waitFor()
  await button('Edit DEV preset', projectModels).click()
  assert.equal(await button('Use global default', dialog).count(), 0)
  await dialog.getByRole('combobox', { name: 'Provider', exact: true }).selectOption('claude')
  await pickModel(dialog, 'opus')
  // The row says where its value is from at once; Saved stands beside it and leaves by itself,
  // so the page itself notes what the row says then.
  const noteSaved = () => page.evaluate(() => {
    window.rowSaved = undefined
    new MutationObserver((_, watch) => {
      const row = document.querySelector('[aria-label="Project model presets"] [aria-label="Edit DEV preset"]')?.parentElement
      if (!row?.querySelector('[role=status]')) return
      watch.disconnect()
      window.rowSaved = row.innerText.split(/\s+/).filter(Boolean)
    }).observe(document.body, { childList: true, subtree: true })
  })
  const rowSaved = async () => (await page.waitForFunction(() => window.rowSaved)).jsonValue()
  await noteSaved()
  await button('Save preset', dialog).click()
  await closed()
  await row('DEV', projectModels).getByText('opus', { exact: true }).waitFor()
  assert.deepEqual(await rowSaved(), ['Saved', 'Project', 'Edit'])
  await text('Saved', row('DEV', projectModels)).waitFor({ state: 'detached' })
  await at('&tab=settings&settings=presets&preset=medium')
  await text('Project', row('DEV', projectModels)).waitFor()
  await looks('project-presets', () => at('&tab=settings&settings=presets&preset=medium'))
  await button('Edit DEV preset', projectModels).click()
  await noteSaved()
  await button('Use global default', dialog).click()
  await closed()
  await row('DEV', projectModels).getByText('sonnet', { exact: true }).waitFor()
  assert.deepEqual(await rowSaved(), ['Saved', 'Global', 'Edit'])

  const delivery = async () => {
    await at('&tab=settings&settings=presets&preset=medium')
    await button('Delivery defaults', projectModels).click()
  }
  await delivery()
  await text('Global', section('Quick fix')).waitFor()
  await text('Suggested', section('Medium feature')).waitFor()
  await button('Direct', section('Quick fix')).click()
  await text('Project', section('Quick fix')).waitFor()
  await button('Use global default', section('Quick fix')).click()
  await text('Global', section('Quick fix')).waitFor()
  assert(await button('Save defaults', dialog).isDisabled())
  await button('Direct', section('Quick fix')).click()
  await rounds.selectOption('7')
  await button('Save defaults', dialog).click()
  await closed()
  assert.deepEqual((await state()).delivery_defaults.sources,
    { quick: 'project', medium: 'suggested', big: 'suggested', sprint: 'suggested', review_rounds: 'project' })
  assert.equal((await state(other)).delivery_defaults.sources.quick, 'global')
  await looks('project-delivery', async () => { await delivery(); await text('Project', section('Quick fix')).waitFor() })
  while (await button('Use global default', dialog).count()) await button('Use global default', dialog).first().click()
  assert.equal(await rounds.inputValue(), '3')
  await button('Save defaults', dialog).click()
  await closed()

  // ---- Draft pull requests, in Settings → GitHub.
  const draft = page.getByRole('checkbox', { name: 'Open a draft PR before review' })
  // The innermost block that holds both the checkbox and where its value is from.
  const drafts = page.locator('div').filter({ has: draft }).filter({ has: page.locator('.source') }).last()
  const github = async () => { await at('&tab=settings&settings=github'); await draft.waitFor() }
  await github()
  await text('Global', drafts).waitFor()
  assert(!await draft.isChecked())
  await draft.check()
  await text('Project', drafts).waitFor()
  await looks('project-github', async () => { await github(); await text('Project', drafts).waitFor() })
  await button('Use global default', drafts).click()
  await text('Global', drafts).waitFor()
  assert(!await draft.isChecked())

  // ---- Command access of the project, and a new project's form.
  await at('&tab=settings')
  const form = page.locator('.field').filter({ has: page.getByRole('group', { name: 'Commands', exact: true }) })
  const commandsAre = mode => until(async () => (await state()).projects.find(p => p.id === project).commands === mode, 'the project to store ' + mode)
  await text('Suggested', form).waitFor()
  await button('Full access', form).click()
  await text('Project', form).waitFor()
  await commandsAre('full')  // Stored by the click, without Save changes.
  await button('Use global default', form).click()
  await text('Suggested', form).waitFor()
  await commandsAre(null)
  assert.equal(await button('Approve for me', form).getAttribute('aria-pressed'), 'true')
  await button('Full access', form).click()
  await commandsAre('full')
  await looks('project-commands', async () => {
    await at('&tab=settings')
    await text('Project', form).waitFor()
    await form.scrollIntoViewIfNeeded()
  })
  await button('Use global default', form).click()
  await commandsAre(null)

  await at('&tab=settings')
  await page.getByRole('button', { name: /^(Switch project|Open navigation)/ }).first().click()
  await button('Add project').click()
  await button('New project', dialog).click()
  await controls(page)
  assert.equal(await button('Small team', dialog).getAttribute('aria-pressed'), 'true')
  const folder = dirname((await state()).projects.find(p => p.id === project).path)
  await dialog.locator('input[placeholder^="/home"]').first().fill(folder + '/third')
  await button('Create project', dialog).click()
  await closed()

  // ---- With no project open, the tab works the same.
  await page.route('**/api/state?*', async route => {
    const response = await route.fetch()
    const json = await response.json()
    await route.fulfill({ response, json: { ...json, projects: [], project_id: null, presets: [], delivery_defaults: null,
      conversations: [], conversation_id: null, runs: [] } })
  })
  await page.goto(url + '/?global=defaults&preset=medium')
  await text('Global', row('DEV', models)).waitFor()
  await button('Edit PLN preset', models).click()
  await button('Cancel', dialog).click()
  await button('Delivery defaults', models).click()
  await text('Global', section('Quick fix')).waitFor()
  await button('Cancel', dialog).click()
  await page.unroute('**/api/state?*')
  await shot('global-defaults-done')
}
