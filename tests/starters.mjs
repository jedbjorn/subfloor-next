import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { offerModels, runsOn, openModels } from './model_field.mjs'

export async function starters(page, url, { project, custom, other, queued }, shot) {
  const button = name => page.getByRole('button', { name, exact: true })
  const setup = button('Suggested presets')
  const fill = button('Fill missing presets')
  const field = name => page.getByLabel(name + ' model', { exact: true })
  const preview = page.getByRole('region', { name: 'Suggested presets' })
  const state = async () => (await page.request.get(url + '/api/state?project=' + project)).json()
  const endpoint = url + '/api/projects/' + project
  const settings = url + '/?project=' + project + '&tab=settings&settings=presets&preset=big'
  const posts = []
  page.on('request', r => { if (r.method() === 'POST') posts.push(r.url()) })
  const open = async () => {
    const cache = page.waitForResponse(r => r.url().endsWith('/api/models'))
    await page.goto(settings)
    await cache
    await setup.click()
    assert.equal(await field('Astra').inputValue(), 'gpt-6.10-astra')
  }
  await offerModels(page, { claude: ['discard-this', 'my-planner-id'] })
  await open()
  await button('Claude Code').click()
  assert.equal(await field('Fable').inputValue(), 'fable')
  assert.match(await preview.innerText(), /Claude Code · fable · high/)
  await field('Fable').selectOption('discard-this')
  await button('Switch project, current project Calculator').click()
  await page.getByRole('dialog', { name: 'Navigation' }).getByText('fresh', { exact: true }).click()
  await button('Switch project, current project fresh').waitFor()
  assert.equal(new URL(page.url()).searchParams.get('project'), other)
  assert.deepEqual(posts, [])

  await open()
  await button('Both · usage reserve').click()
  assert.equal(await field('Fable').inputValue(), 'fable')
  await field('Fable').selectOption('my-planner-id')
  await field('Fable').blur()
  await page.waitForFunction(() => !document.getAnimations().some(a => a instanceof CSSTransition))
  assert.match(await preview.innerText(), /15 to fill · 1 kept/)
  assert.match(await preview.innerText(), /Kept · Codex · personal/)
  assert.equal(await preview.locator('td').count(), 16)
  await controls(page)
  await shot('suggested-presets')
  assert((await page.request.post(url + '/api/preferences', { data: { theme: 'Light' } })).ok())
  await page.waitForFunction(() => document.documentElement.dataset.theme === 'Light')
  await page.waitForFunction(() => !document.getAnimations().some(a => a instanceof CSSTransition))
  await shot('suggested-presets-light')
  await page.setViewportSize({ width: 390, height: 844 })
  await controls(page)
  await page.evaluate(() => document.fonts.ready)
  const quickFix = preview.locator('tbody tr').filter({ has: page.getByText('DEV', { exact: true }) })
    .locator('td').filter({ hasText: 'Quick fix' })
  const fallbackLines = await quickFix.getByText(/^→ Claude Code · sonnet · medium$/).evaluate(el => {
    const text = document.createRange()
    text.selectNodeContents(el)
    return new Set([...text.getClientRects()].map(rect => rect.top)).size
  })
  assert.equal(fallbackLines, 2, 'the DEV Quick fix fallback wraps on a phone')
  await shot('suggested-presets-phone')
  await page.setViewportSize({ width: 320, height: 680 })
  assert(await preview.evaluate(el => el.scrollWidth <= el.clientWidth))
  assert.deepEqual(posts, [])

  // Race an independent edit of an existing alternate. Reload the preview
  // without dropping the newly chosen model or the other tab's opt-in.
  custom.fallback.effort = 'low'
  assert((await page.request.post(endpoint + '/presets', { data: custom })).ok())
  await fill.click()
  await button('Reload preview').waitFor()
  assert.deepEqual((await state()).presets, [custom])
  await button('Reload preview').click()
  await fill.waitFor()
  assert.equal(await field('Fable').inputValue(), 'my-planner-id')
  await fill.click()
  await page.getByText('Saved 15 new presets · 1 kept').waitFor()
  const saved = await state()
  const find = (role, workload = 'big') => saved.presets.find(p => p.role === role && p.workload === workload)
  assert.equal(saved.projects.find(p => p.id === project).mode, 'solo')
  assert.equal(saved.presets.length, 16)
  assert.deepEqual(find('ADM', 'question'), custom)
  assert.deepEqual(find('REV').fallback, { provider: 'codex', model: 'gpt-6.10-astra', effort: 'medium', allow_unknown: false })
  assert.equal(saved.presets.filter(p => p.fallback?.allow_unknown === false).length, 15)
  assert.deepEqual(posts, [endpoint + '/presets/fill', endpoint + '/presets/fill'])
  assert.equal(await setup.count(), 0)
  // The heading keeps one line on a phone.
  await page.setViewportSize({ width: 390, height: 844 })
  assert(await page.getByRole('heading', { name: 'Model presets' }).evaluate(el => el.getClientRects().length === 1 && el.offsetHeight < 40))
  await shot('presets-phone')
  await button('Edit ADM preset').click()
  await button('Use global default').click()
  await setup.waitFor()
  await setup.click()
  await button('Claude Code').click()
  await fill.click()
  await page.getByText('Saved 1 new preset · 15 kept').waitFor()
  const changed = (await state()).presets.find(p => p.role === 'ADM' && p.workload === 'big')
  assert.equal(changed.provider, 'claude')
  assert.equal(changed.fallback, null)

  await page.setViewportSize({ width: 1366, height: 850 })
  await page.goto(url + '/?project=' + project + '&conversation=' + queued)
  const lead = button('Choose lead model')
  await runsOn(lead, /Codex default/)
  await page.goto(url + '/?project=' + project + '&draft=DEV')
  for (const [label, expected] of [['Something big', 'gpt-6.10-astra'], ['Medium feature', 'gpt-6.3-sol'],
    ['Quick fix', 'gpt-6.3-sol'], ['Ask a question', 'gpt-6.3-luna']]) {
    await (await openModels(page)).getByRole('button', { name: label, exact: true }).click()
    await runsOn(lead, new RegExp(expected))
    assert.equal(await button('Ask').getAttribute('aria-pressed'), 'true')
  }
  const { name, dev, machine_id, environment_revision, verify } = saved.projects.find(p => p.id === project)
  assert((await page.request.post(endpoint, { data: { name, dev, mode: 'small', target_id: machine_id, verify, environment_revision } })).ok())
  await page.goto(url + '/?project=' + project + '&tab=sprints')
  await button('Start sprint').click()
  for (const [role, model] of [['DEV', 'gpt-6.10-astra'], ['PLN', 'my-planner-id'], ['REV', 'opus']]) {
    await runsOn(button('Choose ' + role + ' model'), new RegExp(model + ' · high'))
  }
  console.log('✓ Suggested presets, both themes, phone, project switch, conflict recovery, manual reset, chat and sprint')
}
