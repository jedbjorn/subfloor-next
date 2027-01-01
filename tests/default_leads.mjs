// Run via integration.py --default-leads-ui: what a role without a saved preset
// shows in Settings, the composer, the sprint form and DevOps, and the way back.
import { strict as assert } from 'node:assert'
import { existsSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project, phase, meter] = process.argv.slice(2)
const origin = 'http://127.0.0.1:' + port
const url = origin + '/?project=' + project
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const page = await browser.newPage({ viewport: { width: 1366, height: 900 } })
page.setDefaultTimeout(15000)
const issues = []
page.on('pageerror', e => issues.push(e.message))
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const dialog = page.getByRole('dialog')
const lead = button('Choose lead model')
/** Desktop and phone, light and dark: nothing wider than the page. */
async function shots(name) {
  for (const theme of ['Dark', 'Light']) {
    assert((await page.request.post(origin + '/api/preferences', { data: { theme } })).ok())
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
    for (const [size, width, height] of [['phone', 390, 844], ['desktop', 1366, 900], ['wide', 1920, 1080]]) {
      await page.setViewportSize({ width, height })
      await page.waitForTimeout(250)
      const wide = await page.evaluate(() => [...document.querySelectorAll('body, main, dialog, dialog .body, .page-body, .composer, .composer .helpers')]
        .filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
      assert.deepEqual(wide, [], name + ' ' + size)
      if (process.env.SF_SCREENSHOTS)
        await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/defaults-${phase}-${name}-${size}-${theme.toLowerCase()}.png` })
    }
  }
}
const role = name => page.locator('.role').filter({ has: page.getByRole('button', { name: 'Edit ' + name + ' preset' }) })
/** The line, once the host has said which model runs. */
async function shows(text, control = lead) {
  await control.getByText(text, { exact: true }).waitFor().catch(async e => { throw new Error(text + ' is not ' + await control.innerText().catch(() => 'shown'), { cause: e }) })
}
const presets = () => page.goto(url + '&tab=settings&settings=presets')

try {
  await presets()
  await button('Quick fix').click()
  if (phase === 'nothing') {
    await role('DEV').getByText('No model connected').waitFor()
    assert.equal(await page.getByText(/^Sign in to Claude Code or Codex/).count(), 1)
    await shots('presets')
    await page.goto(url + '&draft=DEV')
    await page.getByText(/^Sign in to Claude Code or Codex/).first().waitFor()
    assert.match(await lead.innerText(), /No model connected/)
    await button('Subagents').waitFor()
    await shots('composer')
    await page.goto(origin + '/?ops=1')
    await page.getByText(/^Sign in to Claude Code or Codex/).waitFor()
    await page.getByLabel('Message DevOps').fill('Check the machines')
    assert(await button('Send message').isDisabled())
    await shots('devops')
    console.log('✓ With nothing connected each screen says what to connect')
  } else if (phase === 'before') {
    await page.goto(url + '&draft=DEV')
    await shows('Ask a question · Sol high')
  } else if (phase === 'elsewhere') {
    // Sol was used up outside Subfloor. The reading is held, so both screens
    // open on what is known, then follow by themselves. Nothing is sent.
    const held = meter + '/fixture-reading-held'
    writeFileSync(held, '')
    const posts = []
    const other = await browser.newPage()
    for (const screen of [page, other]) {
      screen.on('request', r => { if (r.method() === 'POST') posts.push(r.url()) })
      await screen.goto(url + '&draft=DEV')
      await shows('Ask a question · Sol high', button('Choose lead model', screen))
    }
    rmSync(held)
    for (const screen of [page, other]) await shows('Ask a question · Opus high', button('Choose lead model', screen))
    assert.match(await lead.getAttribute('title'), /Sol is at its limit until \d/)
    assert.deepEqual(posts.filter(u => /runs|refresh/.test(u)), [])
    console.log('✓ A limit reached outside Subfloor shows on two open screens by itself, after one reading')
  } else if (phase === 'limit') {
    // Sol is first and at its limit: every place names Opus, and says why.
    await page.goto(url + '&draft=DEV')
    await shows('Ask a question · Opus high')
    assert.match(await lead.getAttribute('title'), /^Claude Code · opus · high effort · Sol is at its limit until \d/)
    await shots('limit')
    // The cards name no model; the one behind takes over, so there is nothing to report.
    await lead.click()
    assert.doesNotMatch(await dialog.getByRole('group', { name: 'Model presets' }).innerText(), /Sol|Opus|%/i)
    assert.equal(await dialog.getByText(/at its limit/).count(), 0)
    await shots('limit-picker')
    // The person's own pick has no fallback: that model, and what is wrong with it.
    await page.setViewportSize({ width: 1366, height: 900 })
    await dialog.getByRole('combobox', { name: 'Provider', exact: true }).selectOption('codex')
    await dialog.getByRole('combobox', { name: 'Model', exact: true }).selectOption('gpt-6.2-sol')
    await dialog.getByRole('combobox', { name: 'Reasoning effort' }).selectOption('medium')
    await button('Use this model', dialog).click()
    await shows('Sol medium')
    await page.locator('.picker').getByText(/^Sol is at its limit until \d/).waitFor()
    await shots('limit-configured')
    await lead.click()
    await button('Ask a question', dialog).click()
    await shows('Ask a question · Opus high')
    // The turn runs on exactly the model the line named.
    await page.setViewportSize({ width: 1366, height: 900 })
    await page.getByLabel('Message', { exact: true }).fill('Which model answers?')
    const sent = page.waitForResponse(r => r.url().endsWith('/runs') && r.request().method() === 'POST')
    await button('Send message').click()
    const { id, conversation_id } = await (await sent).json()
    let run
    for (let n = 0; n < 200 && run?.status !== 'complete'; n++) {
      run = (await (await page.request.get(origin + '/api/state?project=' + project + '&conversation=' + conversation_id)).json()).runs.find(r => r.id === id)
      await page.waitForTimeout(200)
    }
    assert.deepEqual([run.status, run.provider, run.model, run.effort], ['complete', 'claude', 'opus', 'high'])
    // When the first model returns the chat offers it, without switching.
    await shows('Ask a question · Opus high')
    writeFileSync(meter, '10')
    assert((await page.request.post(origin + '/api/models/refresh', { data: {} })).ok())
    const back = page.getByRole('button', { name: /^Switch back to Sol/ })
    await back.waitFor()
    await shows('Ask a question · Opus high')
    writeFileSync(meter, '100')
    assert((await page.request.post(origin + '/api/models/refresh', { data: {} })).ok())
    await shows('Ask a question · Opus high')
    await back.waitFor({ state: 'hidden' })
    // The seats of a sprint. Settings keeps the order.
    await page.goto(url + '&tab=sprints')
    await button('Start sprint').first().click()
    await shows('Something big · Fable high', button('Choose PLN model', dialog))
    await shows('Something big · Opus high', button('Choose DEV model', dialog))
    await shows('Something big · Opus medium', button('Choose REV model', dialog))
    await shots('limit-sprint')
    await presets()
    await button('Quick fix').click()
    await role('DEV').getByText('gpt-6.2-sol').waitFor()
    // DevOps: its own pick and the default.
    await page.setViewportSize({ width: 1366, height: 900 })
    await page.goto(origin + '/?ops=1')
    const model = button('Choose DevOps model')
    await shows('Opus - medium | Default', model)
    await model.click()
    await dialog.getByRole('combobox', { name: 'Provider' }).selectOption('codex')
    await dialog.getByRole('combobox', { name: 'Model', exact: true }).selectOption('gpt-6.3-astra')
    await dialog.getByRole('combobox', { name: 'Reasoning effort' }).selectOption('low')
    await dialog.getByRole('button', { name: /^(Apply|Use)/ }).filter({ hasNotText: 'default' }).first().click()
    await shows('Astra - low | Configured', model)
    await page.getByText(/^Astra is at its limit until \d/).waitFor()
    await shots('limit-devops')
    console.log('✓ With the first choice at its limit each screen names the model that runs, and the turn runs on it')
  } else if (phase === 'stopped') {
    await page.goto(url + '&draft=DEV')
    await shows('Ask a question · No model can run now')
    await page.getByText(/^Every default model for this role is at 90% usage or more/).waitFor()
    await shots('stopped')
    await lead.click()
    await dialog.getByText(/^Every default model for this role is at 90% usage or more/).waitFor()
    console.log('✓ With no model able to run the line says so')
  } else {
    // Every role: what runs now and what stands behind it.
    await role('DEV').getByText('gpt-6.2-sol').waitFor()
    for (const [name, first, behind] of [
      ['PLN', /^fable$/m, 'Then gpt-6.3-astra → opus → kimi-k3.1-pro'],
      ['DEV', /^gpt-6\.2-sol$/m, 'Then opus → deepseek-v4.1-flash'],
      ['REV', /^opus$/m, 'Then kimi-k3.1-pro → gpt-6.3-astra'],
      ['ADM', /^gpt-6\.2-sol$/m, 'Then sonnet → deepseek-v4.1-flash'],
    ]) {
      const text = await role(name).innerText()
      assert.match(text, first)
      assert(text.includes(behind) && text.includes('Suggested'), text)
      assert(text.includes(name === 'REV' ? 'medium effort' : 'high effort'), text)
    }
    await shots('presets')

    // One's own choice, and back.
    await button('Edit PLN preset').click()
    assert.equal(await dialog.getByRole('combobox', { name: 'Provider', exact: true }).inputValue(), 'claude')
    assert.equal(await button('Use global default', dialog).count(), 0)
    await shots('editor')
    // The default's fallbacks come along; one goes, the others stay in order.
    assert.equal(await dialog.getByRole('button', { name: /^Remove fallback/ }).count(), 3)
    await dialog.getByRole('button', { name: /^Remove fallback/ }).first().click()
    await dialog.getByRole('combobox', { name: 'Provider', exact: true }).selectOption('opencode')
    await dialog.getByRole('combobox', { name: 'Model', exact: true }).selectOption('ollama-cloud/kimi-k3.1-pro')
    await button('Save preset').click()
    await dialog.waitFor({ state: 'detached' })
    await role('PLN').getByText('ollama-cloud/kimi-k3.1-pro').waitFor()
    await role('PLN').getByText(/At 90% → Claude Code · opus .*, then kimi-k3\.1-pro/).waitFor()
    assert.doesNotMatch(await role('PLN').innerText(), /Suggested/)
    await button('Edit PLN preset').click()
    await button('Use global default', dialog).click()
    await dialog.waitFor({ state: 'detached' })
    await role('PLN').getByText('fable', { exact: true }).waitFor()
    await role('PLN').getByText(/^Then gpt-6\.3-astra/).waitFor()

    // The composer names the preset and model; hovering it says what stands behind.
    await page.goto(url + '&draft=PLN')
    await page.waitForFunction(() => /· Fable high$/.test(document.querySelector('[aria-label="Choose lead model"]')?.innerText.trim() ?? ''))
    assert.match(await lead.getAttribute('title'), /Then gpt-6\.3-astra, opus, kimi-k3\.1-pro/)
    await lead.click()
    await shots('picker')
    await page.keyboard.press('Escape')
    await page.goto(url + '&draft=DEV')
    await page.waitForFunction(() => /· Sol high$/.test(document.querySelector('[aria-label="Choose lead model"]')?.innerText.trim() ?? ''))
    await shots('composer')

    // A sprint: three seats, each on its own row.
    await page.goto(url + '&tab=sprints')
    await button('Start sprint').first().click()
    await shows('Something big · Fable high', button('Choose PLN model', dialog))
    await shows('Something big · Opus medium', button('Choose REV model', dialog))
    await shots('sprint')

    // DevOps has the same.
    await page.goto(origin + '/?ops=1')
    const model = button('Choose DevOps model')
    await shows('Opus - medium | Default', model)
    await model.click()
    await dialog.getByText(/^Default · .*opus.*medium/).waitFor()
    await dialog.getByText('Then gpt-6.3-astra, kimi-k3.1-pro').waitFor()
    await shots('devops')
    await dialog.getByRole('combobox', { name: 'Provider' }).selectOption('codex')
    await dialog.getByRole('checkbox').check()
    await dialog.getByRole('button', { name: /^(Apply|Use)/ }).filter({ hasNotText: 'default' }).first().click()
    const send = async text => {
      await page.getByLabel('Message DevOps').fill(text)
      const sent = page.waitForResponse(r => r.url().endsWith('/api/ops/runs'))
      await button('Send message').click()
      const reply = await sent
      assert(reply.ok(), await reply.text())
      return reply.json()
    }
    const saved = async () => (await (await page.request.get(origin + '/api/ops')).json())
    await send('Check with my own model')
    assert.equal((await saved()).choice.provider, 'codex')
    assert(!(await saved()).standard)
    await page.waitForFunction(() => !document.querySelector('[aria-label="Cancel"], .working'))
    await model.click()
    await dialog.getByText(/^New chats · /).waitFor()
    await dialog.getByRole('checkbox').check()
    await button('Use default', dialog).click()
    await shows('Opus - medium | Default', model)
    await send('Check on the default again')
    assert((await saved()).standard)
    assert.equal((await saved()).choice.model, 'opus')
    console.log('✓ Settings, composer, sprint and DevOps show the default and what stands behind it, and lead back to it')
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
