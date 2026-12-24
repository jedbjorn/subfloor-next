import { strict as assert } from 'node:assert'
import { pickModel, modelValue } from './model_field.mjs'

// Run only in browser.mjs against the disposable repository and both fixture CLIs.
export async function continuity(page, shot) {
  const button = name => page.getByRole('button', { name, exact: true })
  const field = name => page.getByLabel(name, { exact: true })
  const transcript = page.getByRole('log', { name: 'Conversation' })
  const lead = button('Choose lead model')
  const viewport = page.viewportSize()
  await page.setViewportSize({ width: 1366, height: 850 })

  async function theme(value) {
    await button('Settings').click()
    const picker = page.getByRole('combobox', { name: 'App theme' })
    if (await picker.inputValue() !== value) {
      await picker.selectOption(value)
      await button('Save preferences').click()
    }
    await page.locator('html[data-theme="' + value + '"]').waitFor()
    assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).colorScheme), value.toLowerCase())
  }

  async function ask(prompt, index) {
    await field('Message').fill(prompt)
    await button('Send message').click()
    const reply = transcript.locator('article').nth(index)
    await reply.locator('.markdown').waitFor({ timeout: 20_000 })
    return reply
  }

  try {
    await theme('Light')
    await page.reload()
    await page.locator('html[data-theme="Light"]').waitFor()
    await shot('light-settings')
    for (const [view, ready] of [['Sprints', '.board'], ['Docs', '.read'], ['Roadmap', '.board']]) {
      await button(view).click()
      await page.locator(ready).waitFor()
      assert.equal(await page.locator('main').evaluate(el => getComputedStyle(el).colorScheme), 'light')
      await shot('light-' + view.toLowerCase())
    }

    await button('Feature #2 · Add calculator UI').click()
    await button('Chat with DEV').click()
    await button('Ask').click()
    await page.getByLabel('Workload', { exact: true }).selectOption('question')
    assert.match(await lead.innerText(), /Codex/)
    const first = 'Trace the addition helper from the calculator screen.'
    const second = 'Which arithmetic operation is under test?'
    const initial = await ask(first, 0)
    const previous = await initial.locator('.markdown').innerText()
    assert.match(previous, /read-only/)
    const conversation = new URL(page.url()).searchParams.get('conversation')
    assert(conversation)
    const resumed = await ask(second, 1)
    await resumed.getByText('Session resumed', { exact: true }).waitFor()
    await shot('light-chat')
    await button('Settings').click()
    await page.getByText('Last dispatch · Native session resumed', { exact: true }).waitFor()
    await button('View chat').click()
    await resumed.getByText('Session resumed', { exact: true }).waitFor()
    assert.equal(new URL(page.url()).searchParams.get('conversation'), conversation)

    await lead.click()
    await page.getByRole('combobox', { name: 'Provider' }).selectOption('claude')
    await pickModel(page, 'sonnet')
    await field('Reasoning effort').selectOption('medium')
    await button('Apply to chat').click()
    const selected = await lead.innerText()
    assert.match(selected, /Claude Code.*sonnet.*medium/)
    const switched = await ask('repeat context for this feature', 2)
    await switched.getByText('Model switched', { exact: true }).waitFor()
    const context = await switched.locator('.markdown').innerText()
    for (const part of [first, previous, second, 'Add calculator UI', 'Two plus three returns five.', 'Use the tested addition helper.']) {
      assert(context.includes(part), 'Missing context after switching providers: ' + part)
    }
    await page.reload()
    await transcript.getByText('Model switched', { exact: true }).waitFor()
    await button('Settings').click()
    await page.getByText('Last dispatch · Fresh session', { exact: true }).waitFor()
    await page.getByText('Lead switched', { exact: true }).waitFor()
    await page.getByRole('progressbar', { name: 'History bytes used at last dispatch' }).waitFor()
    await button('View chat').click()
    await transcript.getByText('Model switched', { exact: true }).waitFor()
    assert.equal(new URL(page.url()).searchParams.get('conversation'), conversation)
    assert.equal(await lead.innerText(), selected)
    assert.equal(await transcript.locator('article').count(), 3)
    await shot('continuity')
    console.log('✓ Light theme, native resume, provider switch with history and linked scope, persisted lead selection')
  } finally {
    await theme('Dark')
    if (viewport) await page.setViewportSize(viewport)
  }
}
