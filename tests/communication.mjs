import { strict as assert } from 'node:assert'
import { keepUsual } from './model_field.mjs'
import { openHelp } from './help.mjs'
import { currentMarker } from './chat_marker.mjs'

export async function communication(page, url, data, shot) {
  const unexpected = []
  const context = page.context()
  await context.route(/^https?:\/\/(?!127\.0\.0\.1:)/, route => {
    unexpected.push(route.request().url())
    return route.abort()
  })
  context.on('request', request => {
    // Opening Markdown in MD Converter takes and releases a private read-only view.
    if (request.method() === 'GET' || request.method() === 'HEAD'
      || new URL(request.url()).pathname.startsWith('/api/markdown/views')) return
    // Only the original tab enters chats or starts the feature draft.
    if (request.frame().page() === page) {
      if (currentMarker(request)) return
      if (request.method() === 'POST' && request.url() === url + '/api/projects/' + data.project + '/new-chat') {
        assert.deepEqual(request.postDataJSON(), { role: 'DEV', lane: 1 })
        return
      }
    }
    unexpected.push(request.url())
  })
  // Exercise explicit copy and its failure state without touching a real clipboard.
  await page.addInitScript(() => Object.defineProperty(navigator, 'clipboard', {
    value: { async writeText(text) {
      if (window.copied) throw Error('Clipboard unavailable')
      window.copied = text
    } },
  }))
  const log = page.getByRole('log', { name: 'Conversation' })
  const md = log.locator('.markdown')
  const composer = page.getByLabel('Message', { exact: true })
  const link = name => md.getByRole('link', { name })
  const button = name => page.getByRole('button', { name, exact: true })
  async function chat(id) {
    await page.goto(url + '/?conversation=' + id)
    await md.waitFor()
  }
  async function size(width, name) {
    await page.setViewportSize({ width, height: width === 1366 ? 850 : 844 })
    await page.evaluate(() => document.fonts.ready)
    const overflow = await page.locator('body, main, .scroll, .prompt, .reply, .markdown, .code-block, .composer')
      .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
    assert.deepEqual(overflow, [], 'horizontal overflow at ' + width)
    if (name) await shot(name)
  }
  await chat(data.simple)
  assert.equal(await md.locator('p').innerText(), 'The add function is in calculator.py.')
  assert.deepEqual(await md.locator('code').allTextContents(), ['add', 'calculator.py'])
  const previous = await md.locator('code').first().elementHandle()
  const activity = log.locator('.activity')
  assert.equal(await activity.locator('strong').innerText(), 'both')
  assert.equal(await activity.locator('a').count(), 0)
  await composer.fill('Draft in progress')
  async function steer(body) {
    const response = await page.request.post(url + '/api/runs/' + data.live + '/steer',
      { data: { id: crypto.randomUUID(), body } })
    assert(response.ok(), await response.text())
  }
  await steer('Use **both** pairs.')
  await activity.locator('em').waitFor()
  assert.equal(await activity.locator('a,button').count(), 0)
  assert.match(await log.locator('.update').innerText(), /Use \*\*both\*\* pairs/)
  assert(await composer.evaluate(el => document.activeElement === el))
  assert.equal(await composer.inputValue(), 'Draft in progress')
  await steer('Finish now.')
  await md.nth(1).waitFor()
  assert.equal(await activity.count(), 0)
  assert(await previous.evaluate(el => el.isConnected))
  console.log('✓ Live formatted text, inert partial links, plain operator steering and stable chat focus')
  await chat(data.build)
  assert.equal(await md.locator('strong').first().innerText(), 'Fixed the total.')
  assert.deepEqual(await md.locator('tr').last().locator('td').allTextContents(), ['3 + 2', '1', '5'])
  assert.equal(await md.locator('a[data-output]').getAttribute('data-output'), data.output)
  await size(1366, 'communication')
  await size(390, 'communication-phone')
  await size(320)
  const draft = 'Check returns next.'
  await composer.fill(draft)
  const original = page.url()
  for (const [label, target, heading] of [
    [/Feature #1 · Line totals/, 'roadmap&feature=' + data.feature, 'Feature #1 · Line totals'],
    [/Spec #1 · Invoice totals · revision 1/, 'docs&doc=' + data.doc, 'Sum the amounts'],
  ]) {
    const record = link(label)
    assert.equal(await record.getAttribute('href'), '/?tab=' + target + '&project=' + data.project)
    const [opened] = await Promise.all([context.waitForEvent('page', { timeout: 7500 }), record.click()])
    // A document reads in MD Converter, where its H1 is the document title.
    await (target.startsWith('docs') ? opened.locator('.read iframe[title="MD Converter"]').contentFrame()
      .getByText(heading, { exact: true }).first() : opened.getByRole('heading', { name: heading, exact: true }))
      .waitFor({ timeout: 7500 })
    assert(await opened.evaluate(() => window.opener === null && !document.referrer))
    assert.equal(new URL(opened.url()).searchParams.get('project'), data.project)
    await opened.close()
  }
  const help = await openHelp(page, link(/How to inspect/), 'delivery.html#inspect-and-close')
  assert.match(await help.locator('main :target').innerText(), /Inspect and close/)
  await help.close()
  assert.equal(page.url(), original)
  assert.equal(await composer.inputValue(), draft)
  await link('Calculation results').click()
  await page.frameLocator('dialog iframe[title="MD Converter"]').getByText(/Both orders return/).waitFor()
  const proof = page.url()
  assert.equal(new URL(proof).searchParams.get('conversation'), data.build)
  await button('Close').click()
  await button('Ask another role').click()
  assert.match(await page.getByLabel('Source text').inputValue(), /\[Calculation results\]\(totals.md\)/)
  await button('Cancel').click()
  assert.equal(await composer.inputValue(), draft)
  console.log('✓ Verified Local result, feature and spec, Help, private proof and a preserved draft during handoff')

  // Quote the actual address bar URLs in a synthetic reply. A selected chat,
  // a feature draft and a stream filter all survive ordinary tab changes.
  await size(1366)
  await button('Docs').click()
  await page.getByLabel('Filter by stream').selectOption('unassigned')
  await page.getByRole('button', { name: /Spec #1 · Invoice totals/ }).click()
  await page.locator('.read iframe[title="MD Converter"]').contentFrame().getByText('Sum the amounts', { exact: true }).first().waitFor()
  const spec = page.url()
  assert.equal(new URL(spec).searchParams.get('conversation'), data.build)
  assert.equal(new URL(spec).searchParams.get('stream'), 'unassigned')
  await button('Feature #1 · Line totals').click()
  await page.getByRole('heading', { name: 'Feature #1 · Line totals' }).waitFor()
  const feature = page.url()
  assert.equal(new URL(feature).searchParams.get('conversation'), data.build)
  await page.setViewportSize({ width: 390, height: 844 })
  await button('Chat with DEV').click()
  await keepUsual(page)
  await button('Docs').click()
  await page.getByRole('button', { name: /Spec #1 · Invoice totals/ }).click()
  const fromDraft = page.url()
  assert.equal(new URL(fromDraft).searchParams.get('draft'), 'DEV')
  assert.equal(new URL(fromDraft).searchParams.get('lane'), '1')
  assert.equal(new URL(fromDraft).searchParams.get('context'), data.feature)
  await button('Back to documents').click()
  await button('My outputs').click()
  await page.getByRole('link', { name: 'totals.md', exact: true }).click()
  await page.frameLocator('dialog iframe[title="MD Converter"]').getByText(/Both orders return/).waitFor()
  const library = page.url()
  assert.equal(new URL(library).searchParams.get('context'), data.feature)
  const snapshot = await (await page.request.get(url + '/api/state?conversation=' + data.build)).json()
  snapshot.runs[0].answer = `**Fixed the total.** Both orders returned 5 on Local.

[Feature #1 · Line totals](${feature})
[Spec #1 · Invoice totals · revision 1](${spec})
[Calculation results](${proof})`
  await page.route('**/api/state?*', route => route.fulfill({ json: snapshot }))
  await chat(data.build)
  const docHref = '/?tab=docs&doc=' + data.doc + '&project=' + data.project
  const outputHref = '?tab=chats&output=' + data.output
  assert.deepEqual(await md.locator('a').evaluateAll(links => links.map(a => a.getAttribute('href'))), [
    '/?tab=roadmap&feature=' + data.feature + '&project=' + data.project, docHref, outputHref,
  ])
  await size(390)
  await size(320)
  await md.evaluate(el => el.scrollIntoView({ block: 'center' }))
  await shot('communication-copied-links')
  snapshot.runs[0].answer = `[Spec #1 · Invoice totals](${fromDraft}) · [Calculation results](${library})`
  await chat(data.build)
  const record = link(/Spec #1 · Invoice totals/)
  assert.equal(await record.getAttribute('href'), docHref)
  assert.equal(await link('Calculation results').getAttribute('href'), outputHref)
  const [copiedDoc] = await Promise.all([context.waitForEvent('page', { timeout: 7500 }), record.click()])
  await copiedDoc.locator('.read iframe[title="MD Converter"]').contentFrame().getByText('Sum the amounts', { exact: true }).first().waitFor({ timeout: 7500 })
  await copiedDoc.close()
  await link('Calculation results').click()
  await page.frameLocator('dialog iframe[title="MD Converter"]').getByText(/Both orders return/).waitFor()
  await button('Close').click()
  await page.unroute('**/api/state?*')
  console.log('✓ Copied Doc, Roadmap and proof links resolve without chat, draft or stream context')

  const changed = await page.request.post(url + '/api/preferences', { data: { theme: 'Light' } })
  assert(changed.ok())
  await page.locator('html[data-theme=Light]').waitFor()
  await chat(data.guide)
  assert.equal(await md.locator('em').innerText(), 'committed')
  assert.equal(await md.locator('ol li').count(), 2)
  await size(1366, 'communication-check')
  await size(390, 'communication-check-phone')
  await size(320)
  assert(await md.locator('pre').evaluate(el => el.scrollWidth <= el.clientWidth + 1))
  assert.equal(await page.evaluate(() => window.copied), undefined)
  await button('Copy code').click()
  assert.equal(await page.evaluate(() => window.copied), (await md.locator('pre code').textContent()).trimEnd())
  await button('Copy code').click()
  await md.getByText('Copy failed').waitFor()
  const check = await openHelp(page, link(/Read a check/), 'delivery.html#read-the-result-of-each-dev-check')
  await check.close()
  await page.goto(url + '/?conversation=' + data.receipt)
  await log.locator('.status.blocked').waitFor()
  assert.equal(await log.locator('.receipt a').count(), 0)
  assert.match(await log.locator('.receipt').innerText(), /www.example.invalid failed/)
  await log.getByLabel('Model, history and skills').click()
  const source = await openHelp(page, log.getByRole('link', { name: 'Subfloor docs' }),
    'delivery.html#read-the-result-of-each-dev-check')
  await source.close()
  assert.doesNotMatch(await log.innerText(), /NaN|undefined/)
  await size(320)
  await chat(data.hostile)
  assert.equal(await log.locator('.prompt a, .prompt strong').count(), 0)
  assert.deepEqual(await md.locator('li').allTextContents(), ['[x] Observed', '[ ] Pending'])
  await md.locator('blockquote strong').getByText('Warning').waitFor()
  assert.equal(await md.locator('input,img,script,iframe,video,[onerror]').count(), 0)
  assert.deepEqual(await md.locator('a').allTextContents(), ['Remote'])
  assert.equal(await link('Remote').getAttribute('rel'), 'noopener noreferrer')
  assert.match(await md.innerText(), /<script>alert\(1\)<\/script>/)
  assert(await md.locator('table').evaluate(el => el.scrollWidth > el.clientWidth))
  await size(320)
  assert.deepEqual(unexpected, [])
  console.log('✓ Markdown advice, failed Local receipt, code copy, task state and inert untrusted references at 320px')
}
