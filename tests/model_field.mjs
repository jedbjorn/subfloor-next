// The lead editors list each harness's models (web/src/LeadFields.svelte).
// Choose a listed ID, or type one under Other…, as an operator would.
export function modelFields(scope, fallback = false) {
  return {
    select: scope.getByLabel(fallback ? 'Fallback model' : 'Model', { exact: true }),
    typed: scope.getByLabel(fallback ? 'Fallback model ID' : 'Model ID', { exact: true }),
  }
}

export async function pickModel(scope, id, { fallback = false } = {}) {
  const { select, typed } = modelFields(scope, fallback)
  await select.waitFor()
  if (!await typed.isVisible()) {
    const values = await select.locator('option').evaluateAll(all => all.map(o => o.value))
    if (values.includes(id)) return select.selectOption(id)
    await select.selectOption({ label: 'Other…' })
  }
  await typed.fill(id)
}

// The saved value either way: a listed choice or the typed ID.
export async function modelValue(scope, { fallback = false } = {}) {
  const { select, typed } = modelFields(scope, fallback)
  await select.waitFor()
  return await typed.isVisible() ? typed.inputValue() : select.inputValue()
}

// What a model control says, once the host has answered: the line, and on
// hover the full id with where it comes from and what stands behind it.
export async function runsOn(control, expected, never) {
  let said = ''
  for (let n = 0; n < 100; n++) {
    said = await control.getAttribute('aria-busy') === 'true' ? '' : await control.innerText() + '\n' + await control.getAttribute('title')
    if (expected.test(said) && !never?.test(said)) return
    await control.page().waitForTimeout(100)
  }
  throw new Error(`Expected ${expected}${never ? ' and not ' + never : ''}, but the control says: ${said}`)
}

// A model control opens one dialog: the four presets, and below them a specific model (web/src/ModelPicker.svelte).
export const presetNames = { big: 'Something big', medium: 'Medium feature', quick: 'Quick fix', question: 'Ask a question' }

/** Opens the dialog of a model control, named as its button. */
export async function openModels(scope, control = 'Choose lead model') {
  await scope.getByRole('button', { name: control, exact: true }).click()
  const dialog = (scope.page?.() ?? scope).getByRole('dialog', { name: control, exact: true })
  await dialog.waitFor()
  return dialog
}

export async function pickPreset(scope, workload, control) {
  const dialog = await openModels(scope, control)
  await dialog.getByRole('button', { name: presetNames[workload], exact: true }).click()
  await dialog.waitFor({ state: 'hidden' })
}

/** New chat offers the choice over the draft. Escape keeps the usual preset. */
export async function keepUsual(page) {
  const dialog = page.getByRole('dialog', { name: 'Choose lead model', exact: true })
  await dialog.waitFor()
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'hidden' })
}
