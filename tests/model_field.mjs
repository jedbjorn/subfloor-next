// The lead editors offer each harness's list (web/src/LeadFields.svelte). Nobody types a model.
export function modelField(scope, fallback = false) {
  return scope.getByLabel(fallback ? 'Fallback model' : 'Model', { exact: true })
}

/** Makes the harness lists longer: { codex: ['gpt-7-example'], claude: [...] }. Before the page loads.
 * Returns how to undo it. */
export async function offerModels(page, more) {
  const lists = /\/api\/models\/(available|refresh)$/
  await page.route(lists, async route => {
    const response = await route.fetch()
    const json = await response.json()
    const available = json.available ?? json
    for (const [provider, ids] of Object.entries(more)) {
      const listed = available[provider]
      listed?.models?.push(...ids.filter(id => !listed.models.some(m => m.id === id)).map(id => ({ id, label: id })))
    }
    await route.fulfill({ response, json })
  })
  return () => page.unroute(lists)
}

export async function pickModel(scope, id, { fallback = false } = {}) {
  await modelField(scope, fallback).selectOption(id)
}

export async function modelValue(scope, { fallback = false } = {}) {
  return modelField(scope, fallback).inputValue()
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
