import { strict as assert } from 'node:assert'
import { writeFileSync, rmSync } from 'node:fs'
import { pickModel } from './model_field.mjs'

// The preset editor lists each harness's own models. tests/model_list_ui.py
// checks what was saved and steers the fixture CLIs through their config dirs.
export async function modelList(page, url, { project, claude }, shot) {
  const button = (name, root = page) => root.getByRole('button', { name, exact: true })
  const field = name => page.getByLabel(name, { exact: true })
  const dialog = page.getByRole('dialog')
  const provider = field('Provider')
  const model = field('Model')
  const typed = field('Model ID')
  const effort = field('Reasoning effort')
  const status = dialog.getByRole('status').filter({ hasText: /Refresh|Reading|Sign in|built-in|From/ })
  const options = locator => locator.locator('option').evaluateAll(all => all.map(o => o.textContent.trim()))
  const levels = () => effort.locator('option').evaluateAll(all => all.map(o => o.value))
  const settings = url + '/?project=' + project + '&tab=settings&settings=presets&preset=question'
  async function theme(value) {
    assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
    await page.locator('html[data-theme="' + value + '"]').waitFor()
    await settled()
  }
  async function settled() {
    await page.waitForFunction(() => !document.getAnimations().some(a => a instanceof CSSTransition))
  }
  async function picture(name) {
    await page.mouse.move(0, 0)
    await settled()
    await shot(name)
  }
  async function save() {
    await button('Save preset').click()
    await page.getByText('Saved', { exact: true }).waitFor()
  }
  async function fits() {
    const overflow = await page.locator('dialog, dialog .body, .fields, .field')
      .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
    assert.deepEqual(overflow, [])
  }

  await page.goto(settings)
  await theme('Dark')
  await button('Edit DEV preset').click()
  await provider.selectOption('claude')
  await status.getByText(/From Claude Code · updated just now/).waitFor()
  assert.deepEqual(await options(model), ['Claude Code default', 'Opus · opus', 'Sonnet · sonnet', 'Haiku · haiku', 'Other…'])
  assert.equal(await model.inputValue(), '')
  assert.equal(await typed.count(), 0)
  await dialog.getByText('Fixture Large · Everyday work', { exact: true }).waitFor()
  assert.deepEqual(await levels(), ['', 'low', 'medium', 'high', 'xhigh', 'max'])
  await picture('model-list-dark')
  await model.selectOption('haiku')
  assert.deepEqual(await levels(), ['', 'low'])
  await dialog.getByText('Fixture Small · Quick answers', { exact: true }).waitFor()
  await model.selectOption('sonnet')
  assert.deepEqual(await levels(), ['', 'low', 'medium', 'high'])
  // Keyboard: the list is a native select.
  await model.focus()
  await page.keyboard.press('ArrowDown')
  assert.equal(await model.inputValue(), 'haiku')
  await page.keyboard.press('ArrowUp')
  assert.equal(await model.inputValue(), 'sonnet')
  await effort.selectOption('medium')
  await fits()
  await picture('model-list-chosen-dark')
  await theme('Light')
  await picture('model-list-light')
  await page.setViewportSize({ width: 390, height: 844 })
  await fits()
  await picture('model-list-phone')
  await page.setViewportSize({ width: 1366, height: 850 })
  await save()
  console.log('✓ Claude Code lists its models by name, effort follows the model, keyboard choice and saving the ID')

  // A saved ID that the harness no longer lists stays selected as typed.
  await button('Edit REV preset').click()
  assert.equal(await model.inputValue(), ' other')
  assert.equal(await typed.inputValue(), 'retired-model')
  assert.equal(await effort.inputValue(), 'high')
  await save()
  await button('Edit PLN preset').click()
  await provider.selectOption('claude')
  await model.selectOption({ label: 'Other…' })
  await typed.waitFor()
  assert(await typed.evaluate(el => el === document.activeElement))
  await typed.fill('typed-new-model')
  await effort.selectOption('low')
  await picture('model-list-other')
  await save()

  // Codex lists through app-server model/list.
  await button('Edit ADM preset').click()
  assert.equal(await provider.inputValue(), 'codex')
  await status.getByText(/From Codex · updated/).waitFor()
  assert((await options(model)).includes('Owner Model · owner-model'))
  await pickModel(page, 'owner-model')
  assert.deepEqual(await levels(), ['', 'low', 'medium', 'high'])
  await effort.selectOption('high')
  await page.getByLabel('Switch to Claude Code at 90% usage').check()
  assert.deepEqual((await options(field('Fallback model'))).slice(0, 2), ['Claude Code default', 'Opus · opus'])
  await field('Fallback model').selectOption('haiku')
  assert.deepEqual(await field('Fallback effort').locator('option').evaluateAll(all => all.map(o => o.value)), ['', 'low'])
  await fits()
  await picture('model-list-codex-fallback')
  await page.getByLabel('Switch to Claude Code at 90% usage').uncheck()
  await save()

  // Refresh reads the CLI again. Signing out leaves a fixed hint.
  await button('Edit DEV preset').click()
  assert.equal(await model.inputValue(), 'sonnet')
  writeFileSync(claude + '/fixture-models.json', JSON.stringify([
    { value: 'opus', name: 'Opus', resolved: 'claude-fixture-large', description: 'Fixture Large · Everyday work' },
    { value: 'fixture-next', name: 'Next', resolved: 'claude-fixture-next', description: 'Fixture Next · New', efforts: ['high'] },
  ]))
  await button('Refresh Claude Code models', dialog).click()
  await dialog.locator('option', { hasText: 'Next · fixture-next' }).waitFor({ state: 'attached' })
  // Sonnet is no longer listed. The saved ID stays, as a typed value.
  assert.equal(await typed.inputValue(), 'sonnet')
  await model.selectOption('fixture-next')
  assert.deepEqual(await levels(), ['', 'high'])
  rmSync(claude + '/fixture-models.json')
  writeFileSync(claude + '/fixture-signed-out', '')
  await button('Refresh Claude Code models', dialog).click()
  await status.getByText('Sign in under Connections to list models.').waitFor()
  assert.deepEqual(await options(model), ['Claude Code default', 'Other…'])
  assert.equal(await typed.inputValue(), 'fixture-next')
  await theme('Dark')
  await picture('model-list-signed-out')
  rmSync(claude + '/fixture-signed-out')
  await button('Cancel').click()
  console.log('✓ Saved unknown ID kept, Other… accepts an ID, Codex list, Refresh re-reads and the signed-out hint')
}
