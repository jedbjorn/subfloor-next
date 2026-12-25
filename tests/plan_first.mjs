// The offer to take work to its role, and planning first on the Roadmap. Run by integration.py --plan-first.
import { strict as assert } from 'node:assert'

export async function planFirst(page, url, data, shot) {
  const { say, chats } = data
  const composer = page.getByLabel('Message', { exact: true })
  const log = page.getByRole('log', { name: 'Conversation' })
  const offer = role => page.getByRole('group', { name: 'Offered to ' + role })
  const button = (name, root = page) => root.getByRole('button', { name, exact: true })
  const route = key => new URL(page.url()).searchParams.get(key)
  const pressed = () => page.getByRole('group', { name: 'Quick starts' }).getByRole('button', { pressed: true }).locator('b').allInnerTexts()
  const posts = []
  page.on('request', r => { if (r.method() === 'POST' && r.url().endsWith('/runs')) posts.push(r.postDataJSON()) })
  async function theme(value) {
    assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
  }
  async function looks(name) {
    for (const [width, height, suffix] of [[1366, 850, ''], [390, 844, '-phone']]) {
      await page.setViewportSize({ width, height })
      assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth), name + suffix + ' scrolls sideways')
      for (const value of ['Light', 'Dark']) {
        await theme(value)
        await page.waitForTimeout(300)
        await shot(name + suffix + '-' + value.toLowerCase())
      }
    }
    await page.setViewportSize({ width: 1366, height: 850 })
  }
  async function tell(text) {
    await composer.fill(text)
    await composer.press('Enter')
  }

  // ---- DEV's reply offers PLN. One click opens a draft with what was worked out; nothing is sent.
  await page.setViewportSize({ width: 1366, height: 850 })
  await page.goto(url + '/?conversation=' + chats.DEV)
  await log.locator('.markdown').first().waitFor()
  await tell(say.new)
  await offer('PLN').waitFor({ timeout: 20000 })
  assert.match(await offer('PLN').innerText(), /PLN\s*· Discount codes on invoices/)
  assert(!(await log.innerText()).includes('subfloor-handoff'))
  await looks('offer')
  const sent = posts.length
  await button('Take it to PLN').click()
  await page.waitForURL(u => u.searchParams.get('draft') === 'PLN')
  const draft = await composer.inputValue()
  assert(draft.startsWith('Discount codes on invoices\n\nUnverified context from DEV.'), draft)
  assert(draft.includes('> Open: do codes stack?') && draft.includes('/?conversation=' + chats.DEV + '&turn='), draft)
  assert.deepEqual(await pressed(), ['Start a mini-sprint'])
  assert.equal(posts.length, sent, 'the draft is the person\'s to send')
  await looks('draft')
  // Edited, left and opened again: the person's version stays and nothing is added twice.
  await composer.fill(draft.replace('> Open: do codes stack?', '> Codes do not stack.'))
  await page.goBack()
  await offer('PLN').waitFor()
  await button('Take it to PLN').click()
  await page.waitForURL(u => u.searchParams.get('draft') === 'PLN')
  assert.equal(await composer.inputValue(), draft.replace('> Open: do codes stack?', '> Codes do not stack.'))
  await button('Send message').click()
  await page.waitForURL(u => !!u.searchParams.get('conversation'))
  assert.notEqual(route('conversation'), chats.DEV)
  const post = posts.at(-1)
  assert(post.role === 'PLN' && post.kind === 'ask' && post.starter === 'mini-sprint' && !post.prompt.includes('do codes stack?'), JSON.stringify(post))
  await page.getByRole('link', { name: 'Open source result' }).waitFor()
  console.log('✓ One click takes DEV\'s notes to an editable PLN draft; it is sent once, as the person left it')

  // ---- The person goes on with DEV instead: the fix opens and nothing is offered again.
  await page.goto(url + '/?conversation=' + chats.DEV)
  await offer('PLN').waitFor()
  await tell(say.just)
  const form = page.getByRole('dialog', { name: 'Start quick fix' })
  await form.waitFor({ timeout: 20000 })
  await page.keyboard.press('Escape')
  await form.waitFor({ state: 'hidden' })
  assert.equal(await offer('PLN').count(), 1, 'one offer in the chat')

  // ---- REV hands the bug it found to DEV, as a quick fix to check and send.
  await page.goto(url + '/?conversation=' + chats.REV)
  await log.locator('.markdown').first().waitFor()
  assert.equal(await page.getByRole('button', { name: /^Start (sprint|mini-sprint)/ }).count(), 0)
  await tell(say.bug)
  await offer('DEV').waitFor({ timeout: 20000 })
  await button('Take it to DEV').click()
  await page.waitForURL(u => u.searchParams.get('draft') === 'DEV')
  assert.deepEqual(await pressed(), ['UI fix or bug'])
  assert((await composer.inputValue()).startsWith('Make add return the sum'))
  assert.equal(await page.getByRole('button', { name: /^Start (sprint|mini-sprint)/ }).count(), 0, 'DEV starts fixes only')
  await looks('bug')
  await page.goto(url + '/?project=' + data.project + '&draft=PLN')
  await page.getByRole('button', { name: /^Start a sprint/ }).waitFor()
  console.log('✓ "Just do it" is done by DEV without a second offer; REV\'s bug becomes a quick fix to send')

  // ---- Roadmap: without a spec the next step is PLN, with one it is the work. Both stay possible.
  const primary = async (project, feature) => {
    await page.goto(url + '/?project=' + project + '&tab=roadmap&feature=' + feature)
    const detail = page.getByRole('dialog', { name: 'Feature' })
    await button('Plan with PLN', detail).waitFor()
    const section = detail.locator('section').filter({ has: page.getByRole('heading', { name: 'Work on this feature' }) })
    await section.scrollIntoViewIfNeeded()
    assert.equal(await button('Plan with PLN', section).isEnabled(), true)
    assert.equal(await section.getByRole('button', { name: /^Start / }).isEnabled(), true)
    return (await section.locator('.primary').allInnerTexts()).map(t => t.trim())
  }
  assert.deepEqual(await primary(data.project, data.clear), ['Start sprint'])
  assert.deepEqual(await primary(data.project, data.vague), ['Plan with PLN'])
  await looks('roadmap-no-spec')
  assert.deepEqual(await primary(data.solo, data.lone), ['Plan with PLN'])
  // A mini-sprint has no form: a draft that says go, for the person to send.
  await button('Start mini-sprint').click()
  await page.waitForURL(u => u.searchParams.get('draft') === 'PLN')
  assert.match(await composer.inputValue(), /^Start a mini-sprint for feature #1 as it is written\. Go\.$/)
  assert.equal(await page.locator('dialog[open]').count(), 0)
  await looks('mini-sprint-draft')
  await page.goto(url + '/?project=' + data.solo + '&tab=sprints')
  await button('Plan with PLN').waitFor()
  assert.equal(await page.getByRole('button', { name: /^Start / }).count(), 0)
  await looks('sprints-solo')

  // ---- A concluded mini-sprint reads as one, with PLN's words, its spec and docs.
  await page.goto(url + '/?project=' + data.project + '&review=' + data.mini)
  const review = page.locator('.delivery-review')
  await review.getByText('Mini-sprint concluded').first().waitFor()
  await review.getByText('The calculator now adds both inputs.').first().waitFor()
  await looks('concluded')
  const opened = page.context().waitForEvent('page')
  await review.getByRole('link', { name: 'Open report' }).click()
  const report = await opened
  await report.locator('h1').waitFor()
  assert.match(await report.locator('h1').innerText(), /^Mini-sprint #\d+ · \S/)
  await report.close()
  console.log('✓ The Roadmap plans first without a spec and starts directly with one, also in Solo; PLN\'s conclusion shows')
}
