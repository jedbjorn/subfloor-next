// Global settings → Token analytics (integration.py --token-analytics), over the
// rows tests/token_analytics.py seeded. The figures are its hand count.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { serve } from './serve.mjs'

export async function tokenAnalytics(page, browser, url, { phase, project, other, user, host, portFile }, shot) {
  const button = (name, root = page) => root.getByRole('button', { name, exact: true })
  const region = page.getByRole('region', { name: 'Token analytics', exact: true })
  const settled = () => page.locator('.analytics[aria-busy=false] .view').waitFor()
  const cards = async () => Object.fromEntries(await region.locator('.stat-card').evaluateAll(all => all.map(
    card => [card.querySelector('.label').textContent, card.querySelector('.value').textContent])))
  const panel = name => region.locator('.panel-card').filter({ hasText: name })
  const big = name => panel(name).locator('.big').innerText()
  const sessions = region.locator('.session')
  const sessionDays = region.locator('.session-day')
  const openSessionDays = async () => {
    for (const day of await sessionDays.all()) {
      if (await day.getAttribute('open') === null) await day.locator(':scope > summary').click()
      await day.locator('.session').first().waitFor()
    }
  }
  const chartTitle = region.locator('.graph .title')
  const pick = async (name, value) => { await region.getByLabel(name, { exact: true }).selectOption(value); await settled() }
  const press = async name => { await button(name, region).click(); await settled() }
  const figures = (input, output, read, write, reasoning, agents) => ({
    'Input': input, 'Output': output, 'Cache read': read, 'Cache write': write,
    ...(reasoning == null ? {} : { 'Reasoning': reasoning }), 'Agents / day': agents })

  // ---- The tab, from Global settings.
  await page.goto(url + '/?project=' + project + '&global=1')
  await button('Token analytics').click()
  await settled()
  await region.getByRole('heading', { name: 'Token Analytics' }).waitFor()

  if (phase === 'empty') {
    assert.deepEqual(await cards(), figures('0', '0', '0', '0', null, '0.0'))
    assert.equal(await big('Favorite model by role'), '—')
    assert.equal(await big('Peak day'), '—')
    for (const name of ['Features shipped', 'Specs shipped', 'Docs outstanding']) assert.equal(await big(name), '0')
    await region.getByText('No sessions in the loaded window.').waitFor()
    assert.equal(await button('More ↓ (7 more days)').count(), 0)
    await button('Shell Hours', region).click()
    await region.getByText('No recorded shell activity in this window. Hourly rates are unavailable.').waitFor()
    await shot('token-analytics-empty')
    return
  }

  // ---- A week of everything.
  assert.deepEqual(await cards(), figures('7.2k', '5.2k', '14.1k', '900', '400', '0.9'))
  assert.equal(await region.getByText('2 projects', { exact: true }).count(), 1)
  assert.equal(await sessions.count(), 0)
  await openSessionDays()
  assert.equal(await sessions.count(), 7)
  assert.equal(await big('Peak day'), '17.3k')
  assert.equal(await big('Features shipped'), '1')
  assert.equal(await big('Docs outstanding'), '1')
  assert.match(await panel('Favorite model by role').innerText(), /DEV\s*gpt-5\.2\s*— 2 session\(s\)/)
  assert.equal(await chartTitle.innerText(), 'Total tokens — last 7 days — all projects · all harnesses')
  assert.equal(await page.getByText('PRIVATE', { exact: false }).count(), 0)

  // ---- The chart reads a day under the pointer and with the arrow keys.
  const graph = region.locator('.graph [role=group]')
  await graph.focus()
  for (let i = 0; i < 7; i++) await page.keyboard.press('ArrowRight')
  assert.match(await region.locator('.tip').innerText(), /17\.3k tok\s*1 project/)
  await page.keyboard.press('ArrowLeft')
  assert.match(await region.locator('.tip').innerText(), /2\.0k tok\s*2 projects/)
  await page.keyboard.press('Escape')
  await region.locator('.tip').waitFor({ state: 'detached' })
  const box = await region.locator('.graph svg').boundingBox()
  await page.mouse.move(box.x + box.width - 20, box.y + 40)
  assert.match(await region.locator('.tip').innerText(), /17\.3k tok/)
  await page.mouse.move(0, 0)

  // ---- A card picks what the chart and its title count.
  await region.locator('.stat-card').filter({ hasText: 'Cache read' }).click()
  assert.equal(await chartTitle.innerText(), 'Cache read tokens — last 7 days — all projects · all harnesses')
  await region.locator('.stat-card').filter({ hasText: 'Agents / day' }).click()
  assert.equal(await chartTitle.innerText(), 'Agents active per day — last 7 days — all projects · all harnesses')
  await region.locator('.stat-card').filter({ hasText: 'Agents / day' }).click()

  // ---- A session opens to its counts.
  const fix = sessions.filter({ hasText: 'Fix addition' })
  await fix.locator('summary').click()
  await fix.locator('.stat').filter({ hasText: 'cache read' }).waitFor()
  assert.match(await fix.locator('.detail').innerText(), /2\.3k[\s\S]*1\.3k[\s\S]*3\.8k/i)
  await fix.locator('summary').click()

  // ---- Per shell, and per shell hour.
  await press('Av. / Shell')
  assert.deepEqual(await cards(), figures('1.3k', '972', '2.8k', '180', '80', '0.9'))
  assert.equal(await big('Peak day / shell'), '8.7k')
  await press('Shell Hours')
  assert.deepEqual(await cards(), figures('923', '694', '2.0k', '129', '57', '0.9'))
  assert.equal(await big('Peak day / shell hr'), '4.9k')
  assert.match(await region.locator('.stat-card').first().getAttribute('title'), /over 7\.0 h.*1 of 7 session/)
  await press('Raw')

  // ---- Each filter.
  await pick('Project', other)
  assert.deepEqual(await cards(), figures('2.1k', '1.4k', '1.2k', '300', null, '0.3'))
  await openSessionDays()
  assert.equal(await sessions.count(), 2)
  assert.equal(await chartTitle.innerText(), 'Total tokens — last 7 days — fresh · all harnesses')
  await pick('Project', '')
  await pick('Harness', 'claude')
  assert.equal((await cards())['Input'], '1.9k')
  assert.equal(await chartTitle.innerText(), 'Total tokens — last 7 days — all projects · Claude Code')
  await pick('Harness', '')
  await pick('Model', 'gpt-5.2')
  assert.equal((await cards())['Input'], '3.2k')
  // Another project starts again from every harness and model.
  await pick('Project', project)
  assert.equal(await region.getByLabel('Model', { exact: true }).inputValue(), '')
  await pick('Project', '')

  // ---- Each period, More and Refresh.
  for (const [range, days, input] of [['1M', 30, '11.2k'], ['3M', 90, '12.2k'], ['6M', 180, '12.5k']]) {
    await press(range)
    assert.equal((await cards())['Input'], input)
    assert.match(await chartTitle.innerText(), new RegExp(`last ${days} days`))
  }
  assert.equal(await button('More ↓ (7 more days)').count(), 0)
  await press('1W')
  await press('More ↓ (7 more days)')
  assert.equal((await cards())['Input'], '11.2k')
  assert.match(await chartTitle.innerText(), /last 14 days/)
  assert.equal(await region.getByRole('group', { name: 'Period' }).locator('[aria-pressed=true]').count(), 0)
  await press('Refresh')
  assert.match(await chartTitle.innerText(), /last 7 days/)

  // ---- A reload stays on the tab. It looks right wide, both themes, and on a phone.
  await page.reload()
  await settled()
  assert.match(page.url(), /global=analytics/)
  for (const theme of ['Dark', 'Light']) {
    const saved = await page.request.post(url + '/api/preferences', { data: { theme } })
    assert(saved.ok(), await saved.text())
    for (const [width, height] of [[1920, 1080], [390, 844]]) {
      await page.setViewportSize({ width, height })
      await page.reload()
      await settled()
      await page.waitForFunction(theme => document.documentElement.dataset.theme === theme, theme)
      await page.evaluate(() => document.fonts.ready)
      const overflow = await page.locator('body, main, .analytics, .view, .panels, .cards, .filter-row')
        .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
      assert.deepEqual(overflow, [], theme + ' ' + width)
      await controls(page)
      await shot(`token-analytics-${width}-${theme.toLowerCase()}`)
    }
  }
  await page.setViewportSize({ width: 1366, height: 850 })

  // ---- Only the server owner has the tab.
  const servers = []
  const context = await browser.newContext()
  try {
    const member = await context.newPage()
    await member.goto(await serve(portFile, host, user, servers) + '/?project=' + project + '&global=analytics')
    await member.getByRole('heading', { name: 'Global settings' }).waitFor()
    await member.getByRole('group', { name: 'Global settings sections' }).waitFor()
    assert.equal(await member.getByRole('button', { name: 'Token analytics', exact: true }).count(), 0)
    assert.equal(await member.getByRole('region', { name: 'Token analytics' }).count(), 0)
    assert.equal((await member.request.get(member.url().replace(/\/\?.*/, '') + '/api/server/analytics')).status(), 403)
  } finally {
    await context.close()
    for (const s of servers) await s.close()
  }
  console.log('✓ The Token analytics tab shows each filter, period and mode, and only to the server owner')
}
