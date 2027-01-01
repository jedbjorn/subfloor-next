// Files in a chat and the quick starts' dialogs, in a browser. Run by integration.py --attach.
import { strict as assert } from 'node:assert'
import { writeFileSync } from 'node:fs'
import { settled } from './page.mjs'

export async function attach(page, url, data, shot) {
  const button = (name, on = page) => on.getByRole('button', { name, exact: true })
  const card = name => page.locator(`[data-start="${name}"]`)
  const message = page.getByLabel('Message', { exact: true })
  const send = button('Send message')
  const log = page.getByRole('log', { name: 'Conversation' })
  const dialog = page.getByRole('dialog')
  const box = page.locator('.composer .box')
  const pathOf = on => on.getByRole('combobox', { name: 'Path of a file on this machine' })
  const tiles = on => on.locator('.tile').evaluateAll(all => all.map(t => t.title.split(' · ')[0]))
  const posts = []
  page.on('request', r => { if (r.method() === 'POST' && r.url().endsWith('/runs')) posts.push(r.postDataJSON()) })
  const open = async role => {
    await page.goto(url + '/?project=' + data.project + '&draft=' + role)
    await page.getByRole('group', { name: 'Quick starts' }).waitFor()
  }
  const theme = async value => {
    assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
  }
  async function looks(name, before = async () => {}) {
    for (const [width, height, suffix] of [[1366, 850, ''], [390, 844, '-phone']]) {
      await page.setViewportSize({ width, height })
      await before()
      assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth), name + suffix + ' scrolls sideways')
      for (const value of ['Dark', 'Light']) {
        await theme(value)
        await settled(page)
        await shot(name + suffix + '-' + value.toLowerCase())
      }
    }
    await page.setViewportSize({ width: 1366, height: 850 })
  }
  // A real drag or paste of made-up files, by the events the page hears.
  const give = (how, files, at = 'body') => page.evaluate(([how, files, at]) => {
    const transfer = new DataTransfer()
    for (const f of files) {
      const bytes = f.size ? new Uint8Array(f.size) : Uint8Array.from(atob(f.data), c => c.charCodeAt(0))
      transfer.items.add(new File([bytes], f.name, { type: f.type ?? '' }))
    }
    const target = document.querySelector(at)
    if (how === 'paste') target.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
    else for (const kind of how === 'drag' ? ['dragover'] : ['dragover', 'drop']) {
      target.dispatchEvent(new DragEvent(kind, { dataTransfer: transfer, bubbles: true, cancelable: true }))
    }
  }, [how, files, at])
  const week = { name: 'week-overlap.png', type: 'image/png', data: data.shot }
  const phone = { name: 'phone.png', type: 'image/png', data: data.tall }
  const notes = { name: 'notes.md', data: Buffer.from('# Notes').toString('base64') }

  // ---- The message box: drop, choose, paste, and what is wrong is said in place.
  await open('DEV')
  assert(await send.isDisabled())
  // It ends by itself after a moment, so the page itself notes it.
  await box.evaluate(el => new MutationObserver((_, seen) => {
    if (!el.classList.contains('dropping')) return
    window.dropping = el.querySelector('input.path').placeholder
    seen.disconnect()
  }).observe(el, { attributes: true, attributeFilter: ['class'] }))
  await give('drag', [week])
  assert.equal(await (await page.waitForFunction(() => window.dropping)).jsonValue(), 'Drop to add')
  await page.waitForFunction(() => !document.querySelector('.dropping'))
  await give('drop', [notes, week, { name: 'raw-export.zip', data: 'UEsDBAAA' }, { name: 'recording.mov', size: 25 * 1024 * 1024 + 1 }])
  await box.getByText('· passed on unread').waitFor()
  assert.deepEqual(await tiles(box), ['week-overlap.png', 'notes.md', 'raw-export.zip', 'recording.mov'], 'pictures come first')
  await box.getByText('25.1 MB · over 25 MB').waitFor()
  await box.getByText(/Sent files are deleted when this chat closes/).waitFor()
  await give('paste', [{ name: 'image.png', type: 'image/png', data: data.tall }], 'textarea[aria-label=Message]')
  await page.waitForFunction(() => [...document.querySelectorAll('.tile')].some(t => /^Pasted \d\d\.\d\d\.png/.test(t.title)))
  assert(await page.locator('.composer input[type=file]').isHidden(), 'the browser\'s own file control stays out of sight')
  assert(await pathOf(page.locator('.composer')).isVisible())
  await page.locator('.composer input[type=file]').setInputFiles({ name: 'chosen.txt', mimeType: 'text/plain', buffer: Buffer.from('x') })
  await box.getByText('chosen.txt').waitFor()
  assert(await send.isEnabled(), 'files alone can be sent')
  await looks('box-files')
  await button('Remove chosen.txt').click()
  assert.equal((await tiles(box)).length, 5)

  // ---- A path on the computer the agents work on.
  const path = pathOf(box)
  await path.fill('do')
  await box.getByRole('option', { name: 'docs/' }).waitFor()
  await path.press('Tab')
  await box.getByRole('option', { name: 'docs/price-list.csv' }).waitFor()
  assert.equal(await path.inputValue(), 'docs/')
  await shot('path-suggestions')
  await path.press('ArrowDown')
  assert.equal(await box.getByRole('option', { selected: true }).innerText(), 'docs/week-overlap.png')
  await path.press('ArrowUp')
  await path.press('Enter')
  await box.getByText('CSV · 1 KB').waitFor()
  assert.equal(await path.inputValue(), '')
  await path.fill('docs/week-overlpa.png')
  await path.press('Enter')
  await box.getByText('Not found. Did you mean').waitFor()
  await looks('path-missing')
  await path.press('Escape')
  await path.press('Escape')
  assert.equal(await path.inputValue(), '')
  await path.fill('nothing/here.png')
  await path.press('Enter')
  await box.getByText('Not found', { exact: true }).waitFor()
  await path.press('Escape')
  await path.press('Escape')
  // A path typed in full is that file, also where a longer name begins with it.
  await path.fill('notes/list.txt')
  await box.getByRole('option', { name: 'notes/list.txt.bak' }).waitFor()
  assert.equal(await box.getByRole('option', { selected: true }).count(), 0)
  await path.press('Enter')
  await button('Remove list.txt').click()
  await path.fill('notes/list.txt')
  await box.getByRole('option', { name: 'notes/list.txt.bak' }).waitFor()
  await path.press('ArrowDown')
  await path.press('Enter')
  await button('Remove list.txt.bak').click()
  assert.deepEqual(posts, [], 'Enter in the path line sends nothing')
  // A path pasted alone in the message is that file. Anything else stays text.
  await message.fill('')
  const pasteText = text => message.evaluate((el, text) => {
    el.focus()
    const transfer = new DataTransfer()
    transfer.setData('text/plain', text)
    if (el.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))) document.execCommand('insertText', false, text)
  }, text)
  await pasteText('/api/bookings is slow')
  await page.waitForTimeout(400)
  assert.equal(await message.inputValue(), '/api/bookings is slow')
  await message.fill('')
  const before = (await tiles(box)).length
  await pasteText(data.root + '/docs/price-list.csv')
  await page.waitForFunction(n => document.querySelectorAll('.tile').length === n, before + 1)
  assert.equal(await message.inputValue(), '')
  console.log('✓ The box takes files dropped, chosen, pasted or named by path; what is wrong is said in place')

  // ---- A picture opens large. Arrows go through them, Escape comes back.
  await button('Open week-overlap.png large').click()
  await page.getByText('1 of 2').waitFor()
  await page.keyboard.press('ArrowRight')
  await page.getByText('2 of 2').waitFor()
  await looks('large')
  await page.keyboard.press('Escape')
  assert.equal(await dialog.count(), 0)

  // ---- Sent: shown in the chat, and gone when it closes.
  await button('Ask').click()
  await message.fill('The blocks overlap here.')
  await message.press('Enter')
  await log.getByText('Got the pictures.').waitFor({ timeout: 20000 })
  assert.equal(posts.length, 1)
  assert.equal(posts[0].files.length, 6)
  assert.equal(posts[0].starter, undefined)
  assert.deepEqual(await tiles(box), ['recording.mov'], 'what was refused stays, with its reason')
  await box.getByText('25.1 MB · over 25 MB').waitFor()
  assert.equal(await log.locator('.shot').count(), 2)
  await log.getByRole('link', { name: /notes\.md/ }).waitFor()
  await page.waitForFunction(() => [...document.querySelectorAll('.shot img')].every(i => i.complete && i.naturalWidth))
  await looks('chat-files')
  await log.getByRole('button', { name: 'Open week-overlap.png large' }).click()
  await page.getByText('1 of 2').waitFor()
  await button('Close').click()
  await button('Remove recording.mov').click()
  // Files alone.
  await give('drop', [phone])
  await box.locator('.tile').waitFor()
  await message.press('Enter')
  await log.getByText('Got the file.').waitFor({ timeout: 20000 })
  assert.equal(await log.getByText('See the attached files.').count(), 0, 'the host\'s words are not the person\'s')
  const close = button('Close chat')
  assert.equal(await close.getAttribute('title'), 'Closing deletes 3 pictures and 4 files')
  const chat = new URL(page.url()).searchParams.get('conversation')
  const oldURL = await log.getByRole('link', { name: /notes\.md/ }).getAttribute('href')
  await message.fill('Continue in the same chat')
  await give('drop', [phone])
  await page.waitForFunction(() => !document.querySelector('.tile.waiting'))
  await close.click()
  await log.locator('.gone').getByText('week-overlap.png').waitFor()
  assert.equal(await message.inputValue(), 'Continue in the same chat')
  assert.deepEqual(await tiles(box), ['phone.png'])
  assert.equal(await log.locator('.shot, .doc').count(), 0)
  assert.equal(await log.getByText('Deleted', { exact: true }).count(), 7)
  assert.equal((await page.request.get(new URL(oldURL, url).href)).status(), 410)
  await looks('chat-closed')
  await page.reload()
  await log.locator('.gone').getByText('week-overlap.png').waitFor()
  assert.equal(await log.getByText('Deleted', { exact: true }).count(), 7)
  await message.waitFor()
  assert.equal(await button('Open again').count(), 0)
  console.log('✓ Manual close keeps unsent files, and labels each sent one Deleted without a preview or download')

  const draft = 'Keep the old prices.'
  await message.fill(draft)
  const uploadNote = page.waitForResponse(r => r.url().endsWith('/files?name=next.txt'))
  await give('drop', [{ name: 'next.txt', data: Buffer.from('Keep these prices').toString('base64') }])
  const staged = await (await uploadNote).json()
  await page.waitForFunction(() => !document.querySelector('.tile.waiting'))

  // Returning to DEV 1 restores the draft without reopening the chat or sending it.
  const reopens = []
  page.on('request', r => { if (r.url().endsWith('/reopen')) reopens.push(r.url()) })
  const rail = page.locator('.rail')
  const closed = page.locator('.threads [aria-current="true"]').getByText('Closed', { exact: true })
  await closed.waitFor()
  await rail.getByRole('button', { name: /^PLN 1\b/ }).click()
  await closed.waitFor({ state: 'hidden' })
  assert.equal(await message.inputValue(), '')
  await rail.getByRole('button', { name: /^DEV 1\b/ }).click()
  await closed.waitFor()
  assert.equal(new URL(page.url()).searchParams.get('conversation'), chat)
  assert.equal(await message.inputValue(), draft)
  assert.deepEqual(await tiles(box), ['next.txt'])
  assert.equal(posts.length, 2)
  await send.click()
  await log.getByText(/I keep the old prices beside the new ones/).waitFor({ timeout: 20000 })
  assert.deepEqual(reopens, [])
  assert.equal(posts.length, 3)
  const reply = posts[2]
  assert.deepEqual([reply.conversation_id, reply.role, reply.lane, reply.prompt, reply.files],
    [chat, 'DEV', 1, draft, [staged.id]])
  assert.equal(await log.getByText('Deleted', { exact: true }).count(), 7)
  assert.equal((await page.request.get(new URL(oldURL, url).href)).status(), 410)
  console.log('✓ Returning to a closed chat keeps its draft. Only the new file goes with the reply to DEV 1.')

  // Automatic close while the person types. The original picture is
  // open in a second window when the reply settles.
  await open('PLN')
  await give('drop', [week])
  await page.waitForFunction(() => document.querySelector('.tile') && !document.querySelector('.tile.waiting'))
  await message.fill('Hold this note.')
  await message.press('Enter')
  await log.getByRole('button', { name: 'Open week-overlap.png large' }).waitFor()
  await page.waitForURL(u => !!u.searchParams.get('conversation'))
  const second = await page.context().browser().newPage()
  try {
    await second.goto(page.url())
    await button('Open week-overlap.png large', second).click()
    await second.getByRole('dialog', { name: 'week-overlap.png' }).waitFor()
    await give('drop', [phone])
    await message.fill('A new question for you')
    writeFileSync(data.release, 'done')
    await log.locator('.gone').getByText('week-overlap.png').waitFor({ timeout: 15000 })
    await second.locator('.gone').getByText('week-overlap.png').waitFor()
    assert.equal(await second.getByRole('dialog').count(), 0)
    assert.equal(await message.inputValue(), 'A new question for you')
    assert.deepEqual(await tiles(box), ['phone.png'])
    assert.equal(await log.locator('.shot, .doc').count(), 0)
    await page.reload()
    await log.getByText('Deleted', { exact: true }).waitFor()
    assert.equal(await log.locator('.shot, .doc').count(), 0)
  } finally { await second.close() }
  console.log('✓ Automatic close protects typing, removes open previews across windows and keeps filenames on reload')

  // ---- The dialogs: nothing is asked for. Closing gives the box its own back and keeps what was put in the card.
  await open('PLN')
  await looks('cards-pln')
  await card('start-spec').focus()
  await settled(page)
  await shot('icon-moves')
  await message.fill('A calendar for the week.')
  await card('start-spec').click()
  const text = dialog.getByRole('textbox', { name: 'Start a spec: what it is about, optional' })
  assert.equal(await text.inputValue(), 'A calendar for the week.', 'what stood in the box goes along')
  assert.equal(await message.inputValue(), '')
  assert(await text.evaluate(el => el === document.activeElement))
  await text.fill('For the studio.\n\nA calendar for the week.')
  await give('drop', [week, notes])
  await dialog.getByText('Markdown · 1 KB').waitFor()
  assert.equal(await box.locator('.tile').count(), 0, 'the dialog takes it, not the box behind it')
  await looks('dialog-spec')
  await pathOf(dialog).fill('docs/pri')
  await dialog.getByRole('option').waitFor()
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  assert.equal(await dialog.count(), 1, 'Escape leaves the path first')
  await page.keyboard.press('Escape')
  assert.equal(await dialog.count(), 0)
  assert(await card('start-spec').evaluate(el => el === document.activeElement))
  assert.equal(await message.inputValue(), 'A calendar for the week.', 'the box has its words back')
  assert.equal(await box.locator('.tile').count(), 0)
  // A picture of the box, still on its way, goes along and comes back as well.
  let upload
  await page.route('**/files?name=phone.png', async route => { await new Promise(done => upload = done); await route.continue() })
  await give('drop', [phone])
  await box.locator('.tile.waiting').waitFor()
  await card('start-spec').click()
  assert.equal(await text.inputValue(), 'For the studio.\n\nA calendar for the week.')
  assert.equal(await dialog.locator('.tile').count(), 3)
  upload()
  await page.waitForFunction(() => !document.querySelector('.tile.waiting'))
  await page.keyboard.press('Escape')
  assert.deepEqual(await tiles(box), ['phone.png'])
  await button('Remove phone.png').click()
  await message.fill('')
  await card('start-spec').click()
  assert.equal(await text.inputValue(), 'For the studio.')
  assert.equal(await dialog.locator('.tile').count(), 2)
  await text.fill('A calendar for the week.')
  await text.press('Control+Enter')
  await log.locator('.started').getByText('Start a spec').waitFor({ timeout: 20000 })
  let last = posts.at(-1)
  assert.deepEqual([last.starter, last.kind, last.prompt, last.files.length, last.selection.workload], ['start-spec', 'ask', 'A calendar for the week.', 2, 'medium'])
  await looks('chat-started')

  // A sprint: the specs that are ready, chosen by number.
  await open('PLN')
  assert.match(await card('start-sprint').innerText(), /2 specs ready\./)
  await card('start-sprint').click()
  assert.deepEqual(await dialog.locator('.opt .code').count(), 2)
  assert.equal(await dialog.getByText('Loose idea').count(), 0)
  await page.keyboard.press('2')
  await dialog.getByRole('button', { name: /^Start #\d/ }).waitFor()
  await looks('dialog-sprint')
  await dialog.getByRole('button', { name: /^Start #\d/ }).click()
  await log.locator('.started').getByText('Start a sprint').waitFor({ timeout: 20000 })
  assert.equal(await log.locator('.prompt').count(), 0, 'nothing was written, so nothing is shown as written')
  assert(posts.at(-1).feature_id)

  // A fix is a Build. Where it cannot start, it waits in the box, which says why.
  await open('DEV')
  await looks('cards-dev')
  await card('ui-fix').click()
  await give('paste', [{ name: 'image.png', type: 'image/png', data: data.shot }], 'dialog textarea')
  await dialog.locator('.tile').waitFor()
  await button('Start', dialog).click()
  await log.locator('.started').getByText('UI fix or bug').waitFor({ timeout: 20000 })
  last = posts.at(-1)
  assert.deepEqual([last.starter, last.kind, last.prompt, last.files.length], ['ui-fix', 'build', '', 1])
  console.log('✓ The dialogs keep their drafts, take files and words or nothing, and start the task')

  // ---- An audit and the sweep start with the click.
  for (const [role, name, label] of [
    ['REV', 'ram-audit', 'RAM Audit'], ['REV', 'data-leak-audit', 'Data Leak Audit'],
    ['REV', 'test-audit', 'Test Audit'], ['ADM', 'flag-sweep', 'Flag sweep'],
  ]) {
    await open(role)
    if (name === 'data-leak-audit') await looks('cards-rev')
    if (name === 'flag-sweep') await looks('cards-adm')
    const count = posts.length
    await card(name).click()
    await log.locator('.started').getByText(label).waitFor({ timeout: 20000 })
    assert.equal(posts.length, count + 1)
    assert.equal(posts.at(-1).starter, name)
    await page.getByRole('heading', { name: label }).waitFor()
  }
  console.log('✓ One click starts an audit or the flag sweep')

  // ---- A large picture: the model gets a copy it can take.
  await open('DEV')
  const view = page.waitForResponse(r => r.url().endsWith('/view') && r.request().method() === 'PUT')
  // The browser's protocol does not show a Blob's bytes, so the page measures what it sends.
  await page.evaluate(() => {
    const send = window.fetch
    window.fetch = async (to, init) => {
      if (String(to).endsWith('/view')) window.copied = (await createImageBitmap(init.body)).width
      return send(to, init)
    }
  })
  await give('drop', [{ name: 'wide.png', type: 'image/png', data: data.wide }])
  assert.equal((await view).status(), 200)
  assert.equal(await page.evaluate(() => window.copied), 2000)
  await page.waitForFunction(() => !document.querySelector('.tile.waiting'))
  await button('Remove wide.png').click()

  // ---- With reduced motion the icons stand as drawn.
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await card('ui-fix').hover()
  assert.deepEqual(await card('ui-fix').locator('svg *').evaluateAll(all => [...new Set(all.map(e => getComputedStyle(e).animationName))]), ['none'])
  await settled(page)
  await shot('cards-still')
  await page.emulateMedia({ reducedMotion: null })
  // The start of a row of cards in Solo: no sprint there.
  await page.goto(url + '/?project=' + data.solo + '&draft=PLN')
  await page.getByRole('group', { name: 'Quick starts' }).waitFor()
  assert.equal(await card('start-sprint').count(), 0)
  console.log('✓ Large pictures go as a copy, icons rest with reduced motion, and Solo has no sprint card')
}
