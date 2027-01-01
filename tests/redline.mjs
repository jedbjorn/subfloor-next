// Marking up a picture an agent made, in a browser. Run by integration.py --redline.
import { strict as assert } from 'node:assert'
import { settled } from './page.mjs'

export async function redline(page, url, data, shot) {
  const button = (name, on = page) => on.getByRole('button', { name, exact: true })
  const dialog = page.getByRole('dialog')
  const canvas = page.locator('canvas')
  const message = page.getByLabel('Message', { exact: true })
  const comment = n => page.getByRole('textbox', { name: new RegExp('^Comment ' + n + ',') })
  const comments = page.getByRole('textbox', { name: /^Comment \d/ })
  const general = page.getByRole('textbox', { name: 'General comments' })
  const words = page.getByRole('textbox', { name: 'Text in mark' })
  const chat = url + '/?project=' + data.project + '&conversation=' + data.conversation
  const theme = async value => {
    assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
  }
  const both = async name => {
    for (const value of ['Dark', 'Light']) {
      await theme(value)
      await settled(page)
      await shot(name + '-' + value.toLowerCase())
    }
    await theme('Dark')
  }
  // Points are parts of the picture, so that they hold under any zoom.
  const point = async (x, y) => {
    const box = await canvas.boundingBox()
    return [box.x + x * box.width, box.y + y * box.height]
  }
  const drag = async (from, to) => {
    await page.mouse.move(...await point(...from))
    await page.mouse.down()
    await page.mouse.move(...await point(...to), { steps: 6 })
    await page.mouse.up()
  }
  const click = async (x, y) => page.mouse.click(...await point(x, y))
  const tool = name => button(name, page.getByRole('toolbar', { name: 'Markup' })).click()
  // A choice from the menu gives the keys back to the picture: typing must not change the menu, nor Escape there close.
  const shape = async value => {
    await page.getByRole('combobox', { name: 'Shapes' }).selectOption(value)
    await page.waitForFunction(() => document.activeElement.tagName === 'CANVAS')
  }
  // How much of the mark's red is drawn around a place.
  const red = async (x, y) => canvas.evaluate((el, [x, y]) => {
    const data = el.getContext('2d').getImageData(Math.round(x * el.width) - 6, Math.round(y * el.height) - 6, 12, 12).data
    let found = 0
    for (let i = 0; i < data.length; i += 4) if (data[i] > 200 && data[i + 1] < 90 && data[i + 2] < 90) found++
    return found
  }, [x, y])
  const focused = locator => locator.evaluate(el => el === document.activeElement)

  const errors = []
  page.on('pageerror', e => errors.push(e.message))
  await page.goto(chat)
  await message.fill('Please look:')
  const open = async name => {
    await page.locator('a[data-output]').filter({ hasText: name }).first().click()
    await canvas.waitFor()
  }
  await open('proof.png')
  assert.equal(await comments.count(), 0, 'no list before the first mark')
  await both('redline-empty')
  // With nothing drawn the picture lies as for anyone: it fills the viewer, small or large, and zooms from there.
  const lies = async (zoom, ratio) => {
    await settled(page)
    const [view, image, drawn] = await dialog.evaluate(el => ['.markup > .view', '.sheet img', 'canvas'].map(s => {
      const e = el.querySelector(s), r = e.getBoundingClientRect()
      return s === '.markup > .view' ? [e.clientWidth, e.clientHeight] : [r.width, r.height]
    }))
    for (const side of [0, 1]) assert(Math.abs(image[side] - view[side] * zoom) < 2, 'the picture box: ' + [image, view, zoom])
    const wide = Math.min(image[0], image[1] * ratio)
    assert(Math.abs(drawn[0] - wide) < 2 && Math.abs(drawn[1] - wide / ratio) < 2, 'the canvas covers it: ' + [drawn, image])
  }
  await lies(1, 1366 / 850)
  await button('Zoom in').click()
  await lies(1.25, 1366 / 850)
  await button('Fit image').click()
  await button('Close').click()
  await open('small.png')
  await lies(1, 320 / 200)
  await button('Close').click()
  await open('proof.png')
  // Every shape takes words and says in the message what it stands for.
  const made = [['button', 'Button', [.04, .2], [.2, .3], 'Save changes'], ['card', 'Card', [.25, .28], [.48, .62], 'Totals this week'],
    ['group', 'Group', [.52, .28], [.74, .62], 'Filters'], ['header', 'Header', [.02, .01], [.98, .12], 'Booking'],
    ['footer', 'Footer', [.25, .88], [.95, .97], 'Help and contact'], ['button', 'Button', [.78, .3], [.84, .36], 'A label of thirty characters!!']]
  for (const [i, [kind, name, from, to, text]] of made.entries()) {
    await shape(kind)
    await drag(from, to)
    // Its comment has the keys; Escape gives them back to the picture, where typing goes into the shape.
    await page.waitForFunction(label => document.activeElement.getAttribute('aria-label') === label, 'Comment ' + (i + 1) + ', ' + name)
    await page.keyboard.press('Escape')
    await page.keyboard.type(text)
    await page.keyboard.press('Enter')
    await settled(page)
  }
  await shot('redline-shapes')
  await button('Add to chat').click()
  await dialog.waitFor({ state: 'detached' })
  await page.waitForFunction(() => document.querySelector('.composer .tile.pic') && !document.querySelector('.tile.waiting'))
  assert.equal(await message.inputValue(), ['Please look:', 'Redline of proof.png:',
    ...made.map(([, name, , , text], i) => `${i + 1}. ${name} "${text}"`)].join('\n'))
  await button('Remove redline-proof.png').click()
  await message.fill('Please look:')
  await open('proof.png')

  // A box: its comment has the keys, at 50 characters at most.
  await drag([.24, .24], [.46, .6])
  await comment(1).waitFor()
  await page.waitForFunction(() => document.activeElement.getAttribute('aria-label') === 'Comment 1, Box')
  await page.keyboard.type('Move this up')
  assert.equal(await comment(1).getAttribute('maxlength'), '50')
  // Nothing typed removes a mark or closes the viewer.
  await page.keyboard.press('End')
  await page.keyboard.press('Delete')
  await page.keyboard.press('Home')
  await page.keyboard.press('Backspace')
  await page.keyboard.press('ArrowLeft')
  await page.keyboard.press('Escape')
  assert.equal(await dialog.count(), 1, 'Escape in a comment leaves the viewer open')
  assert.equal(await comments.count(), 1)
  assert.equal(await comment(1).inputValue(), 'Move this up')
  await settled(page)
  assert(await red(.24, .42) > 0, 'the box is drawn')

  // A circle, gone again with Delete and back with Undo.
  await tool('Circle')
  await drag([.52, .28], [.68, .5])
  await comment(2).fill('Too much space')
  await click(.60, .28)
  await page.keyboard.press('Delete')
  assert.equal(await comments.count(), 1)
  await button('Undo').click()
  assert.equal(await comment(2).inputValue(), 'Too much space')

  // A dropdown from the Shapes menu, with words in it: click it and type.
  await shape('dropdown')
  await drag([.75, .14], [.95, .19])
  await comment(3).waitFor()
  await settled(page)
  await click(.86, .165)
  await page.keyboard.type('Sort by')
  assert.equal(await words.inputValue(), 'Sort by')
  assert.equal(await words.getAttribute('maxlength'), '30')
  // Backspace and Delete are the field's own.
  await page.keyboard.press('Backspace')
  await page.keyboard.type('y')
  await page.keyboard.press('Delete')
  await page.keyboard.press('Escape')
  assert.equal(await dialog.count(), 1)
  assert.equal(await comments.count(), 3)
  assert.equal(await words.count(), 0)

  // Free text, then its comment.
  await tool('Text')
  await click(.3, .75)
  await words.fill('Table goes here')
  await words.press('Enter')
  await page.waitForFunction(() => document.activeElement.getAttribute('aria-label') === 'Comment 4, Text')

  // An arrow and a pen stroke, and at six the tools stop.
  await tool('Arrow')
  await drag([.62, .9], [.5, .7])
  await tool('Pen')
  await page.mouse.move(...await point(.7, .72))
  await page.mouse.down()
  for (const [x, y] of [[.74, .8], [.8, .74], [.86, .86], [.9, .76]]) await page.mouse.move(...await point(x, y), { steps: 4 })
  await page.mouse.up()
  assert.equal(await comments.count(), 6)
  for (const name of ['Pen', 'Line', 'Arrow', 'Box', 'Circle', 'Text']) assert(await button(name).isDisabled(), name)
  assert(await page.getByRole('combobox', { name: 'Shapes' }).isDisabled())
  await page.getByText('6 marks is the most. Delete one to draw another.').waitFor()
  await settled(page)
  await drag([.3, .3], [.4, .4])
  assert.equal(await comments.count(), 6)

  // Deleting renumbers. A mark moves with the pointer.
  await click(.56, .8)
  await page.keyboard.press('Delete')
  assert.equal(await comments.count(), 5)
  assert.equal(await comment(5).getAttribute('aria-label'), 'Comment 5, Pen')
  await button('Undo').click()
  assert.equal(await comment(5).getAttribute('aria-label'), 'Comment 5, Arrow')
  await general.fill('g'.repeat(10))
  await general.press('Escape')
  assert.equal(await dialog.count(), 1)
  assert.equal(await general.getAttribute('maxlength'), '200')
  await general.fill('ggg The spacing is off all the way down: line the cards up with the table below them, keep one gutter between columns, and let the header breathe a little more. Sorting belongs above the list, not beside.')
  await settled(page)
  await both('redline-marks')

  // Zoom and scroll: the marks stay on the picture, and are still where one presses.
  await button('Zoom in').click()
  await button('Zoom in').click()
  await settled(page)
  assert(await red(.24, .42) > 0, 'the box stays put under zoom')
  await page.locator('.markup > .view').evaluate(el => { el.scrollLeft = 100; el.scrollTop = 80 })
  await settled(page)
  await click(.24, .5)
  assert.equal(await page.locator('li.chosen input').getAttribute('aria-label'), 'Comment 1, Box')
  await shot('redline-zoomed')
  await button('Fit image').click()
  await settled(page)
  const before = await red(.24, .42)
  await drag([.24, .5], [.2, .5])
  await settled(page)
  assert(before > 0 && await red(.20, .42) > 0 && await red(.24, .42) === 0, 'it moves')
  await button('Undo').click()

  // ---- To the chat: the picture as a file in the message box, the comments added to the draft.
  await button('Add to chat').click()
  await dialog.waitFor({ state: 'detached' })
  const tile = page.locator('.composer .tile.pic')
  await page.waitForFunction(() => document.querySelector('.composer .tile.pic') && !document.querySelector('.tile.waiting'))
  assert.match(await tile.getAttribute('title'), /^redline-proof\.png · /)
  const draft = await message.inputValue()
  assert(draft.startsWith('Please look:\nRedline of proof.png:\n1. Box: Move this up\n2. Circle: Too much space\n3. Dropdown "Sort by"\nGeneral: ggg'), draft)
  await both('redline-box')
  await button('Open redline-proof.png large').click()
  await page.getByRole('dialog', { name: 'redline-proof.png' }).waitFor()
  await settled(page)
  await shot('redline-export')
  await page.keyboard.press('Escape')
  await message.press('Enter')
  const log = page.getByRole('log', { name: 'Conversation' })
  const sent = log.getByRole('button', { name: 'Open redline-proof.png large' })
  await sent.waitFor({ timeout: 20000 })

  // ---- The tile opens large, and from there goes to a spec.
  await sent.click()
  const picker = page.getByRole('combobox', { name: 'Attach to spec' })
  await picker.selectOption(data.spec)
  await page.getByText('Spec #' + data.number + ' · Week view').first().waitFor()
  await both('redline-attached')
  await button('Close').click()

  // ---- Closing drops the marks without a question. A wide and a tall picture, and no tools on a phone.
  for (const name of ['wide', 'tall']) {
    await open(name + '.png')
    await drag([.2, .3], [.6, .7])
    await comment(1).fill('A long one that runs to the very end of the line..')
    await general.fill('Line these up. '.repeat(13))
    await settled(page)
    await shot('redline-' + name)
    await button('Add to chat').click()
    await dialog.waitFor({ state: 'detached' })
    await page.waitForFunction(() => document.querySelector('.composer .tile.pic') && !document.querySelector('.tile.waiting'))
    await button('Open redline-' + name + '.png large').click()
    await settled(page)
    await shot('redline-export-' + name)
    await page.keyboard.press('Escape')
    await button('Remove redline-' + name + '.png').click()
    await message.fill('')
  }
  await open('proof.png')
  assert.equal(await comments.count(), 0)
  await drag([.2, .3], [.6, .7])
  await comment(1).waitFor()
  // The list has taken its place beside the picture.
  await settled(page)
  await click(.9, .9)
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'detached' })
  await open('proof.png')
  assert.equal(await comments.count(), 0, 'closed, the marks are gone')
  await page.setViewportSize({ width: 390, height: 844 })
  await page.getByRole('toolbar', { name: 'Markup' }).waitFor({ state: 'detached' })
  assert.equal(await canvas.count(), 0)
  await shot('redline-phone')
  await page.setViewportSize({ width: 920, height: 700 })
  await canvas.waitFor()
  await shot('redline-narrow')
  // Every button in the title bar is where it looks, down to the narrowest screen with tools.
  for (const width of [861, 920, 975]) {
    await page.setViewportSize({ width, height: 700 })
    await settled(page)
    const covered = await dialog.evaluate(el => [...el.querySelectorAll('.bar button, .bar select, .bar a')].filter(b => {
      const r = b.getBoundingClientRect(), at = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)
      return (at !== b && !b.contains(at)) || r.right > el.getBoundingClientRect().right
    }).map(b => b.getAttribute('aria-label')))
    assert.deepEqual(covered, [], 'covered at ' + width)
  }
  await page.setViewportSize({ width: 861, height: 700 })
  await shot('redline-861')
  await page.setViewportSize({ width: 1366, height: 850 })
  await button('Close').click()

  // Closed while it uploads: picture and comments still arrive, and the picture opened next keeps its own marks.
  await message.fill('')
  let arrive
  const upload = /files\?name=redline-proof/
  await page.route(upload, async route => { await new Promise(done => arrive = done); await route.continue() })
  await open('proof.png')
  await drag([.2, .3], [.6, .7])
  await comment(1).fill('Kept when closed')
  await button('Add to chat').click()
  await button('Adding…').waitFor()
  await button('Close').click()
  await open('wide.png')
  await drag([.2, .3], [.6, .7])
  await comment(1).fill('Still on the wide one')
  const arrived = page.waitForResponse(upload)
  arrive()
  await arrived
  await page.waitForTimeout(600)
  assert.equal(await comment(1).inputValue(), 'Still on the wide one', 'the other viewer stays, with its mark')
  await button('Close').click()
  await page.waitForFunction(() => document.querySelector('.composer .tile.pic') && !document.querySelector('.tile.waiting'))
  await page.waitForFunction(() => document.querySelector('.composer textarea').value)
  assert.equal(await message.inputValue(), 'Redline of proof.png:\n1. Box: Kept when closed')
  await page.unroute(upload)
  await button('Remove redline-proof.png').click()
  await message.fill('')

  // Close in another window while marking the delivered output.
  const posts = []
  page.on('request', r => {
    if (r.method() === 'POST' && /\/(reopen|runs)$/.test(r.url())) posts.push(r.url())
  })
  await open('proof.png')
  await drag([.2, .3], [.6, .7])
  await comment(1).fill('Open it again')
  const result = await page.request.post(url + '/api/conversations/' + data.conversation + '/close', { data: {} })
  assert(result.ok())
  await page.locator('.threads .item[aria-current=true]').getByText('Closed').waitFor()
  assert.equal(await comment(1).inputValue(), 'Open it again')
  await button('Add to chat').click()
  await dialog.waitFor({ state: 'detached' })
  await page.waitForFunction(() => document.querySelector('.composer textarea')?.value.includes('Open it again'))
  await page.waitForFunction(() => document.querySelector('.composer .tile.pic') && !document.querySelector('.tile.waiting'))
  await button('Remove redline-proof.png').click()
  await message.fill('')
  assert.deepEqual(posts, [])
  assert.deepEqual(errors, [])
  console.log('✓ Draw, number, comment, stop at six, move, undo, zoom and add to the chat; keys in a field stay there')
}
