import { strict as assert } from 'node:assert'

export async function projectStars(page, browser, url, { project, fresh, north }, shot) {
  const [calc, two, quill, last] = ['Calculator', 'fresh', 'Quill north', 'Quill south']
  const sidebar = on => on.getByRole('dialog', { name: 'Navigation' })
  const star = (name, on = page) => sidebar(on).getByRole('button', { name: 'Star ' + name, exact: true })
  const names = (on = page) => sidebar(on).locator('.project-name').allTextContents()
  const open = async (on = page) => {
    await on.locator('#workspace-home').click()
    await sidebar(on).waitFor()
  }
  const close = async (on = page) => {
    await sidebar(on).getByRole('button', { name: 'Close', exact: true }).click()
    await sidebar(on).waitFor({ state: 'hidden' })
  }
  const current = name => page.getByRole('button', { name: 'Switch project, current project ' + name }).waitFor()
  const choose = async name => {
    await sidebar(page).getByText(name, { exact: true }).click()
    await current(name)
  }
  const pressed = async (name, value) => assert.equal(await star(name).getAttribute('aria-pressed'), String(value), name)
  const opacity = locator => locator.evaluate(el => getComputedStyle(el).opacity)
  const order = async (expected, why, on = page) => assert.deepEqual(await names(on), expected, why)

  const box = page.getByRole('textbox', { name: 'Message', exact: true })
  const send = async text => {
    const sent = page.waitForResponse(r => r.url().endsWith('/runs') && r.request().method() === 'POST')
    await box.fill(text)
    await page.getByRole('button', { name: 'Send message', exact: true }).click()
    assert((await sent).ok())
  }
  const unused = [last, quill, two, calc]
  // The plain address, as the desktop app loads it, shows the server's first project.
  // The person did not pick it: it stays where it is, also after a reload.
  const arrive = async load => {
    await load()
    await current(calc)
    await open()
  }
  for (const [load, why] of [
    [() => page.goto(url), 'the plain address moves nothing'],
    [() => page.reload(), 'a reload of it moves nothing'],
    [() => page.goto(url), 'reconnecting moves nothing'],
  ]) {
    await arrive(load)
    await order(unused, why)
    await close()
  }
  await send('Hello')
  await open()
  await order([calc, last, quill, two], 'sending in the default project moves it up')
  await page.evaluate(() => localStorage.clear())
  await arrive(() => page.goto(url))
  await order(unused, 'forgotten')
  await choose(calc)
  await open()
  await order([calc, last, quill, two], 'choosing the open project moves it up')
  await page.evaluate(() => localStorage.clear())
  console.log('✓ The project the server falls back to counts only once the person chooses it or sends in it')

  await page.goto(url + '/?project=' + project)
  await current(calc)
  await open()
  await order([calc, last, quill, two], 'a link to a project counts; the unused follow, newest added first')
  for (const name of [calc, two, quill, last]) await pressed(name, false)
  await choose(two)
  await open()
  await order([two, calc, last, quill], 'opening a project moves it up')

  // An agent's turn in another project moves nothing, now or at the next opening.
  const turn = await (await page.request.post(url + '/api/projects/' + north + '/runs', {
    data: { kind: 'ask', prompt: 'Look around', selection: { provider: 'codex', workload: 'medium' } },
  })).json()
  assert(turn.conversation_id, JSON.stringify(turn))
  await page.waitForFunction(async id => {
    const data = await (await fetch('/api/state?conversation=' + id)).json()
    return data.runs.at(-1)?.status === 'complete'
  }, turn.conversation_id, { polling: 300, timeout: 30_000 })
  const projectRow = name => sidebar(page).locator('.item').filter({ hasText: name })
  await projectRow(quill).locator('.signal').waitFor({ state: 'hidden' })
  await order([two, calc, last, quill], 'agent activity while open')
  await close()
  await open()
  await order([two, calc, last, quill], 'agent activity')
  await projectRow(quill).locator('.signal.running, .signal.queued').waitFor({state:'hidden'})
  assert.equal(await projectRow(quill).locator('.signal.result').count(), 0, 'an ordinary Ask is not a new result')
  console.log('✓ Projects are listed by their last use here; agent work moves nothing')

  // Quiet until the row is hovered; one click, and nothing opens or closes.
  await page.mouse.move(900, 800)
  await sidebar(page).locator('input[type=search]').focus()
  assert.equal(await opacity(star(quill)), '0')
  assert.equal(await star(quill).locator('svg').getAttribute('fill'), 'none')
  await sidebar(page).getByText(quill, { exact: true }).hover()
  assert.equal(await opacity(star(quill)), '1')
  const address = page.url()
  await star(quill).click()
  await order([quill, two, calc, last], 'a star sorts to the top')
  await pressed(quill, true)
  assert.equal(await star(quill).locator('svg').getAttribute('fill'), 'currentColor')
  assert.equal(page.url(), address)
  assert(await sidebar(page).isVisible())
  await current(two)
  await star(calc).click()
  await order([calc, quill, two, last], 'the last used first among the starred')
  await star(last).click()
  await order([calc, last, quill, two], 'unused starred ones, newest added first')
  await star(last).click()
  await order([calc, quill, two, last], 'unstar')
  await pressed(last, false)
  await page.mouse.move(900, 800)
  assert.equal(await opacity(star(quill)), '1', 'a filled star stays')

  // A project that is gone is ignored.
  await page.evaluate(() => {
    const key = Object.keys(localStorage).find(k => k.startsWith('sf-stars/'))
    localStorage.setItem(key, JSON.stringify([...JSON.parse(localStorage.getItem(key)), 'gone']))
  })
  // A server event can schedule a delayed state read. Start with a fresh
  // snapshot and pause pushes until we measure just the hover requests.
  let muted = true
  await page.routeWebSocket(/\/api\/events(?:\?|$)/, socket => {
    const host = socket.connectToServer()
    host.onMessage(data => { if (!muted) socket.send(data) })
  })
  await page.reload()
  await current(two)
  await open()
  await order([calc, quill, two, last], 'a reload keeps it')
  await pressed(calc, true)
  await pressed(quill, true)
  await pressed(two, false)
  await choose(quill)
  await open()
  await order([quill, calc, two, last], 'an opened project leads its group')
  const search = sidebar(page).getByRole('searchbox', { name: 'Search projects' })
  const searchBox = await search.boundingBox()
  const rowBox = await projectRow(quill).boundingBox()
  assert.equal(searchBox.width, rowBox.width, 'search spans the project list')
  await search.fill('quill')
  await order([quill, last], 'search keeps the order')
  await search.fill('')
  await order([quill, calc, two, last], 'the whole list again')
  const projects = (await (await page.request.get(url + '/api/state')).json()).projects
  for (const project of projects) {
    const row = projectRow(project.name)
    assert(!(await row.innerText()).includes(project.path), 'the path is hidden')
    assert.equal(await row.locator('.sharing').innerText(), project.shared ? 'Shared' : 'Personal')
  }
  await search.fill(projects.find(p => p.id === north).path)
  await order([quill], 'the full hidden checkout path is searchable')
  for (const [label, shared] of [['Personal', false], ['Shared', true]]) {
    await search.fill(label)
    await order([quill, calc, two, last].filter(name => projects.some(p => p.name === name && p.shared === shared)), label)
  }
  await search.fill('')
  console.log('✓ Stars: one click, both groups by last use, search, reload, nothing opens')

  // The keyboard reaches each star after its row, and stays on it as the row moves.
  await sidebar(page).locator('button.project').filter({ hasText: two }).focus()
  await page.keyboard.press('Tab')
  const focused = () => page.evaluate(() => document.activeElement.getAttribute('aria-label'))
  assert.equal(await focused(), 'Star ' + two)
  assert.equal(await opacity(star(two)), '1')
  const before = page.url()
  await page.keyboard.press('Space')
  await order([quill, two, calc, last], 'starred from the keyboard')
  await pressed(two, true)
  assert.equal(await focused(), 'Star ' + two)
  await page.keyboard.press('Enter')
  await order([quill, calc, two, last], 'unstarred from the keyboard')
  assert.equal(await focused(), 'Star ' + two)
  assert.equal(page.url(), before)
  assert(await sidebar(page).isVisible())
  await close()

  // Merely hovering uses the snapshot that backs the header. The caret,
  // transcript and underlying page keep their positions.
  const rail = page.getByRole('button', { name: 'Switch projects', exact: true })
  const draft = 'A draft across projects'
  await box.fill(draft)
  const geometry = await box.boundingBox()
  const reads = []
  const track = req => {
    if (/\/api\/(?:attention|project-badges|state\?)/.test(req.url())) reads.push(req.url())
  }
  page.on('request', track)
  for (let i = 0; i < 2; i++) {
    await rail.hover()
    await sidebar(page).waitFor()
    await projectRow(two).hover()
    assert.deepEqual(await box.boundingBox(), geometry)
    assert(await box.evaluate(el => document.activeElement === el))
    if (i) await page.mouse.click(830, 230)
    else await page.keyboard.press('Escape')
    await sidebar(page).waitFor({state:'hidden'})
  }
  page.off('request', track)
  muted = false
  assert.deepEqual(reads, [])
  // The rail is 25 px with a 7.5 px grip. The list slides out of the edge as the Questions panel does,
  // and the pointer has 270 ms to come back before it slides away over 240 ms.
  assert.deepEqual(await rail.evaluate(el => [el.getBoundingClientRect().width, getComputedStyle(el, '::before').width]), [25, '7.5px'])
  await rail.hover()
  await sidebar(page).waitFor()
  assert.match(await sidebar(page).evaluate(el => getComputedStyle(el).transition), /^transform 0\.34s cubic-bezier\(0\.22, 1, 0\.36, 1\)/)
  await page.mouse.move(900, 500)
  const [stays, slides] = await sidebar(page).evaluate(el => new Promise(done => {
    let stays
    setTimeout(() => stays = el.classList.contains('out'), 150)
    setTimeout(() => done([stays, el.isConnected && !el.classList.contains('out') && getComputedStyle(el).transitionDuration]), 390)
  }))
  assert.deepEqual([stays, slides], [true, '0.24s'])
  await sidebar(page).waitFor({state:'hidden'})
  for (let i = 0; i < 2; i++) {
    for (const name of [two, quill]) {
      await rail.hover()
      await sidebar(page).waitFor()
      await choose(name)
      await sidebar(page).waitFor({state:'hidden'})
    }
    assert.equal(await box.inputValue(), draft)
  }
  await rail.focus()
  await page.keyboard.press('Enter')
  await search.waitFor()
  assert(await search.evaluate(el => document.activeElement === el))
  await close()
  await page.getByRole('button', {name:'Check in',exact:true}).click()
  await page.mouse.move(4, 420)
  await page.waitForTimeout(300)
  assert(!await sidebar(page).isVisible(), 'other dialogs protect the edge')
  await page.keyboard.press('Escape')
  await box.fill('')
  console.log('✓ Hover keeps focus, position and cached badges. Repeated project switches restore the draft')

  // Sending counts too, also while another window of this device has moved on.
  await send('First question')
  await page.waitForURL(/conversation=/)
  await page.getByText('Investigated in read-only mode.').nth(1).waitFor({ timeout: 30_000 })
  const [other] = await Promise.all([page.waitForEvent('popup'), page.evaluate(href => { window.open(href) }, url + '/?project=' + project)])
  await other.getByRole('button', { name: 'Switch project, current project ' + calc }).waitFor()
  await open(other)
  await order([calc, quill, two, last], 'the other window used Calculator', other)
  await close(other)
  // A follow-up in the same chat: nothing is opened, only sent.
  await send('Second question')
  await open(other)
  await order([quill, calc, two, last], 'sending moves a project up', other)
  await other.close()
  console.log('✓ Keyboard, and a message sent here moves its project up')

  const theme = async (on, name) => {
    assert((await on.request.post(url + '/api/preferences', { data: { theme: name } })).ok())
    await on.waitForFunction(t => document.documentElement.dataset.theme === t &&
      !document.getAnimations().some(a => a instanceof CSSTransition), name)
  }
  await page.setViewportSize({ width: 1920, height: 1080 })
  await open()
  for (const name of ['Dark', 'Light']) {
    await theme(page, name)
    await page.mouse.move(900, 800)
    await sidebar(page).locator('input[type=search]').focus()
    await shot('stars-1920-' + name)
    await sidebar(page).getByText(two, { exact: true }).hover()
    await shot('stars-1920-hover-' + name)
  }

  // A phone has no hover: every star shows.
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
  const phone = await context.newPage()
  await phone.goto(url + '/?project=' + fresh)
  await phone.getByRole('button', { name: 'Switch projects', exact: true }).tap()
  await sidebar(phone).waitFor()
  assert.equal(await opacity(star(calc, phone)), '1')
  await star(calc, phone).tap()
  await order([calc, two, last, quill], 'a tap stars; each device has its own', phone)
  assert(await sidebar(phone).isVisible())
  const overlap = await sidebar(phone).locator('.item').evaluateAll(rows => rows.some(row =>
    row.scrollWidth > row.clientWidth + 1 || [...row.querySelectorAll('.project > :not(svg):not(.project-text)')].some(sign =>
      sign.getBoundingClientRect().right > row.querySelector('.star').getBoundingClientRect().left + 1)))
  assert(!overlap, 'a row sign lies under its star')
  for (const name of ['Dark', 'Light']) {
    await theme(phone, name)
    await shot('stars-390-' + name, phone)
  }
  await context.close()
  console.log('✓ Stars at 1920 and 390 pixels, dark and light; always shown on touch')
}
