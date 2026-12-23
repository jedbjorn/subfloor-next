// Run via integration.py --default-leads-ui: what a role without a saved preset
// shows in Settings, the composer, the sprint form and DevOps, and the way back.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project, phase] = process.argv.slice(2)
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
    for (const [size, width, height] of [['phone', 390, 844], ['desktop', 1366, 900]]) {
      await page.setViewportSize({ width, height })
      await page.waitForTimeout(250)
      const wide = await page.evaluate(() => [...document.querySelectorAll('body, main, dialog, dialog .body, .page-body, .composer')]
        .filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
      assert.deepEqual(wide, [], name + ' ' + size)
      if (process.env.SF_SCREENSHOTS)
        await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/defaults-${phase}-${name}-${size}-${theme.toLowerCase()}.png` })
    }
  }
}
const role = name => page.locator('.role').filter({ has: page.getByRole('button', { name: 'Edit ' + name + ' preset' }) })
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
    await shots('composer')
    await page.goto(origin + '/?ops=1')
    await page.getByText(/^Sign in to Claude Code or Codex/).waitFor()
    await page.getByLabel('Message DevOps').fill('Check the machines')
    assert(await button('Send message').isDisabled())
    await shots('devops')
    console.log('✓ With nothing connected each screen says what to connect')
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
      assert(text.includes(behind) && text.includes('Default'), text)
      assert(text.includes(name === 'REV' ? 'medium effort' : 'high effort'), text)
    }
    await shots('presets')

    // One's own choice, and back.
    await button('Edit PLN preset').click()
    assert.equal(await dialog.getByRole('combobox', { name: 'Provider', exact: true }).inputValue(), 'claude')
    assert.equal(await button('Back to default', dialog).count(), 0)
    await shots('editor')
    // The default's fallbacks come along; one goes, the others stay in order.
    assert.equal(await dialog.getByRole('button', { name: /^Remove fallback/ }).count(), 3)
    await dialog.getByRole('button', { name: /^Remove fallback/ }).first().click()
    await dialog.getByRole('combobox', { name: 'Provider', exact: true }).selectOption('opencode')
    await dialog.getByLabel('Model ID', { exact: true }).selectOption('ollama-cloud/kimi-k3.1-pro')
    await button('Save preset').click()
    await dialog.waitFor({ state: 'detached' })
    await role('PLN').getByText('ollama-cloud/kimi-k3.1-pro').waitFor()
    await role('PLN').getByText(/At 90% → Claude Code · opus .*, then kimi-k3\.1-pro/).waitFor()
    assert.doesNotMatch(await role('PLN').innerText(), /Default\n/)
    await button('Edit PLN preset').click()
    await button('Back to default', dialog).click()
    await dialog.waitFor({ state: 'detached' })
    await role('PLN').getByText('fable', { exact: true }).waitFor()
    await role('PLN').getByText(/^Then gpt-6\.3-astra/).waitFor()

    // The composer names the model; the picker says what stands behind it.
    await page.goto(url + '&draft=PLN')
    await page.waitForFunction(() => /fable.*high/s.test(document.querySelector('[aria-label="Choose lead model"]')?.textContent ?? ''))
    await lead.click()
    await dialog.getByText('Then gpt-6.3-astra, opus, kimi-k3.1-pro').waitFor()
    await shots('picker')
    await page.keyboard.press('Escape')
    await page.goto(url + '&draft=DEV')
    await page.waitForFunction(() => /sol.*high/s.test(document.querySelector('[aria-label="Choose lead model"]')?.textContent ?? ''))
    await shots('composer')

    // A sprint: three seats, each on its own row.
    await page.goto(url + '&tab=sprints')
    await button('Start sprint').first().click()
    await button('Choose PLN model', dialog).waitFor()
    assert.match(await button('Choose PLN model', dialog).innerText(), /fable/)
    assert.match(await button('Choose REV model', dialog).innerText(), /opus/)
    await shots('sprint')

    // DevOps has the same.
    await page.goto(origin + '/?ops=1')
    const model = button('Choose DevOps model')
    await model.getByText(/opus.*medium/).waitFor()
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
    await model.getByText(/opus.*medium/).waitFor()
    await send('Check on the default again')
    assert((await saved()).standard)
    assert.equal((await saved()).choice.model, 'opus')
    console.log('✓ Settings, composer, sprint and DevOps show the default and what stands behind it, and lead back to it')
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
