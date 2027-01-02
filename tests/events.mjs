// Run only against integration.py's disposable Serve socket and fake provider.
import assert from 'node:assert/strict'
import { serve } from './serve.mjs'
import { pushes } from './pushes.mjs'
import { launch } from './page.mjs'

const [port, socketPath, host, owner, member, project, other] = process.argv.slice(2)
const local = 'http://127.0.0.1:' + port
const servers = []

async function api(url, path, body, status = 200) {
  const res = await fetch(url + '/api/' + path, body && {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body),
  })
  const data = await res.json()
  assert.equal(res.status, status, path + ' · ' + (data?.error || res.status))
  return data
}

const browser = await launch()
const clients = []
const issues = []
async function open(name, href, phone = false, hidden = false) {
  // Listed before the first wait: they open together, and later checks go by this order.
  const client = { name, sockets: 0, frames: [], reads: [], plan: [] }
  clients.push(client)
  const page = await browser.newPage({ viewport: phone ? {width:390,height:844} : {width:1366,height:850} })
  page.setDefaultTimeout(7500)
  if (hidden) await page.addInitScript(() => Object.defineProperty(document, 'hidden', { value: true, configurable: true }))
  client.pushes = await pushes(page)
  page.on('pageerror', e => issues.push(e.message))
  page.on('websocket', socket => {
    client.sockets++
    socket.on('framereceived', ({payload}) => client.frames.push(payload))
  })
  page.on('response', res => {
    const path = new URL(res.url()).pathname
    if (path === '/api/state') client.reads.push({ at: Date.now(), about: new URL(res.url()).searchParams.get('about') })
    if (path.endsWith('/plan')) client.plan.push(new URL(res.url()).searchParams.get('parts'))
  })
  const socket = hidden ? page.waitForEvent('websocket') : undefined
  await page.goto(href)
  if (socket) await socket
  else await page.getByRole('navigation').waitFor()
  return page
}

const visibility = (page, hidden) => page.evaluate(hidden => {
  Object.defineProperty(document, 'hidden', { value: hidden, configurable: true })
  document.dispatchEvent(new Event('visibilitychange'))
}, hidden)
const live = frame => 'live' in JSON.parse(frame)
const changes = client => client.frames.filter(frame => !live(frame)).map(frame => JSON.parse(frame))

// Hold an already decoded response. Even an AbortController cannot take the
// bytes back at this point, so the client must ignore superseded reads.
async function hold(page, part, trigger) {
  await page.evaluate(part => {
    const fetch = window.fetch.bind(window)
    window.fetch = async (path, options) => {
      if (!path.includes(part)) return fetch(path, options)
      window.fetch = fetch
      const response = await fetch(path, options)
      const data = await response.json()
      await new Promise(resolve => { window.release = resolve })
      return Response.json(data, { status:response.status })
    }
  }, part)
  await trigger()
  await page.waitForFunction(() => !!window.release)
  return () => page.evaluate(() => window.release())
}

try {
  const teammate = await serve(socketPath, host, member, servers)
  const outside = 'other@example.test'
  const unrelated = await serve(socketPath, host, outside, servers)
  const phoneUrl = await serve(socketPath, host, owner, servers)
  const base = 'projects/' + project
  const another = 'projects/' + other
  for (const [login, address] of [[outside, unrelated], [member, teammate]]) {
    await api(local, another + '/members', { login, role: 'user' })
    const invitation = (await api(address, 'state')).invitations[0]
    await api(address, 'invitations/' + invitation.id, { action: 'join' })
  }
  const quiet = await open('quiet', local + '/?project=' + project + '&tab=settings')
  const cold = clients.pop()
  await cold.pushes.settled()
  assert.equal(cold.sockets, 1)
  assert.equal(cold.reads.length, 1)
  await quiet.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
  await cold.pushes.settled()
  assert.equal(cold.sockets, 1)
  assert.equal(cold.reads.length, 1)
  await visibility(quiet, true)
  await api(local, 'preferences', {theme:'System'})
  await api(local, 'preferences', {theme:'Light'})
  await cold.pushes.settled()
  assert.equal(cold.reads.length, 1)
  await visibility(quiet, false)
  await quiet.waitForFunction(() => document.documentElement.dataset.theme === 'Light')
  await cold.pushes.settled()
  assert.equal(cold.reads.length, 2)
  assert.equal(cold.sockets, 1)
  await cold.pushes.disconnect()
  await api(local, 'preferences', {theme:'Dark'})
  await quiet.waitForFunction(() => document.documentElement.dataset.theme === 'Dark')
  await cold.pushes.settled()
  assert.equal(cold.reads.length, 3)
  assert.equal(cold.sockets, 2)
  await quiet.close()
  const background = await open('initially hidden', local + '/?project=' + project + '&tab=settings', false, true)
  const backgroundClient = clients.pop()
  await backgroundClient.pushes.settled()
  assert.equal(backgroundClient.sockets, 1)
  assert.equal(backgroundClient.reads.length, 0)
  await visibility(background, false)
  await background.getByRole('navigation').waitFor()
  await backgroundClient.pushes.settled()
  assert.equal(backgroundClient.reads.length, 1)
  await background.close()
  const run = await api(local, base + '/runs', { kind: 'build', prompt: 'Long running private calculation' })
  const endpoint = 'runs/' + run.id
  await api(local, endpoint + '/activity', undefined, 404)
  const steer = body => api(local, endpoint + '/steer', { id: crypto.randomUUID(), body })
  const [desktop, phone, shared, separate] = await Promise.all([
    open('desktop', local + '/?project=' + project + '&tab=sprints'),
    open('phone', phoneUrl + '/?conversation=' + run.conversation_id, true),
    open('member', teammate + '/?project=' + project + '&tab=docs'),
    open('other', unrelated + '/?project=' + other),
  ])
  const activity = phone.locator('.reply .activity')
  await activity.filter({hasText:'I’m checking'}).waitFor()
  const draft = phone.getByLabel('Message', {exact:true})
  await draft.fill('Keep this draft')
  await steer('Stream private samples')
  await phone.getByLabel('Accepted by Codex', { exact: true }).waitFor()
  const seen = n => Promise.all([
    desktop.locator('.board .live').getByText(n).waitFor(),
    activity.filter({hasText:n}).waitFor(),
  ])
  // The steer itself is a change that every page reads. Count the samples after that.
  await seen(/Private sample [2-5]\b/)
  await Promise.all(clients.map(c => c.pushes.settled()))
  for (const c of clients) { c.reads = []; c.frames = [] }
  await seen(/Private sample 8\b/)
  for (const c of clients) {
    console.log('  %s · %d reads · %d events · %d bytes', c.name, c.reads.length, c.frames.length, c.frames.join('').length)
  }
  for (const c of clients) {
    assert.equal(c.sockets, 1)
    // The text is in the event: nobody reads for it, and nobody else hears it.
    assert.deepEqual(c.reads, [])
    if (['desktop','phone'].includes(c.name)) assert(c.frames.length >= 2 && c.frames.every(live))
    else assert.deepEqual(c.frames, [])
  }
  assert.equal(await draft.inputValue(), 'Keep this draft')
  await api(local, 'preferences', {theme:'Light'})
  await phone.waitForFunction(() => document.documentElement.dataset.theme === 'Light')
  // An answer on its way while the turn speaks is older than what it said.
  await clients[1].pushes.settled()
  const releaseRead = await hold(phone, '/api/state?', () => steer('Include tax in private samples'))
  await activity.filter({hasText:/Private sample 9\b/}).waitFor()
  await releaseRead()
  await clients[1].pushes.settled()
  await activity.filter({hasText:/Private sample 9\b/}).waitFor()
  await phone.getByLabel('Accepted by Codex', { exact: true }).nth(1).waitFor()
  for (const c of clients.slice(2)) assert.deepEqual(c.frames, [])
  for (const c of clients) { await c.pushes.settled(); c.reads = []; c.frames = []; c.plan = [] }
  await api(local, base + '/docs', {title:'Published calculation',kind:'doc',body:'Shared notes'})
  await shared.getByText(/^Doc #\d+ · Published calculation$/).first().waitFor()
  assert.doesNotMatch(await shared.locator('body').innerText(), /Private sample|Include tax/)
  assert.doesNotMatch(await separate.locator('body').innerText(), /Published calculation/)
  // A Doc is read as the project's row and its records, without a chat or a card.
  assert.deepEqual(changes(clients[2]), [{project, about:'records'}])
  assert.deepEqual(clients[2].reads.map(r => r.about), ['records'])
  assert.deepEqual(clients[2].plan, ['docs'])
  assert.deepEqual(cold.plan, [])
  assert.deepEqual(clients[3].frames, [])
  console.log('✓ Private activity on both devices, drafts, steering and shared Docs')

  const legacy = new WebSocket(unrelated.replace(/^http/, 'ws') + '/api/events')
  const legacyFrames = []
  legacy.addEventListener('message', ({data}) => legacyFrames.push(data))
  await new Promise((resolve, reject) => {
    legacy.addEventListener('open', resolve, {once:true})
    legacy.addEventListener('error', reject, {once:true})
  })
  const first = await api(local, base + '/runs', {kind:'build',prompt:'In front of teammate'})
  const second = await api(teammate, base + '/runs', {kind:'build',prompt:'Long running teammate task'})
  await shared.getByRole('button',{name:'Sprints',exact:true}).click()
  const card = shared.locator('.board article').filter({hasText:'Long running teammate task'})
  // Both wait for the running turn. The earlier build belongs to someone else.
  await card.getByText(/^Queued · /).waitFor()
  await card.getByText("Waiting for DEV's current turn").waitFor()
  const queued = (await api(teammate, 'state?review=' + second.id)).runs.find(r => r.id === second.id)
  assert.equal(queued.timing.ahead, 0)
  await clients[3].pushes.settled()
  assert.deepEqual(clients[3].frames, [])
  assert.deepEqual(legacyFrames, [])
  legacy.close()
  for (const c of clients) for (const frame of c.frames) {
    const theirs = c === clients[2] ? run.conversation_id : second.conversation_id
    assert(!frame.includes(theirs) && !(c === clients[2] && frame.includes(first.conversation_id)), c.name + ' · ' + frame)
  }
  await api(local, 'runs/' + first.id + '/cancel', {})
  await card.getByText(/^Queued · /).waitFor()
  await steer('finish now')
  await phone.getByRole('button',{name:'Use as next message'}).waitFor()
  await card.getByText('Steer DEV').click()
  await shared.locator('.reply .activity').waitFor()
  // Ended: nothing live any more, and no error.
  assert.equal(await activity.count(), 0)
  assert.equal(await draft.inputValue(), 'Keep this draft')
  const former = 'state?conversation=' + second.conversation_id
  assert.equal((await api(teammate, former)).runs.at(-1).id, second.id)
  const releaseState = await hold(shared, '/api/state?', () => api(teammate, 'preferences', {theme:'Light'}))
  await api(local, base + '/members', {login:member,role:'remove'})
  await shared.locator('.reply .activity').waitFor({state:'hidden',timeout:4000})
  await releaseState()
  assert.deepEqual((await api(teammate,'state')).projects.map(p => p.id), [other])
  await api(teammate, former, undefined, 404)
  assert.doesNotMatch(await shared.locator('body').innerText(), /I’m checking|Long running teammate task|Published calculation/)
  await api(local, another + '/members', {login:member,role:'remove'})
  await shared.getByRole('heading', {name:'Project access needed'}).waitFor({timeout:4000})
  console.log('✓ Scoped queue and counts, completion, revoked active chat and last membership removal')

  await phone.getByRole('button',{name:'Back to chats'}).click()
  const ask = await api(local, base + '/runs', {kind:'ask',prompt:'Long running unselected chat'})
  const preview = phone.locator('.threads .preview')
  await preview.filter({hasText:'I’m checking'}).waitFor()
  const send = body => api(local, 'runs/' + ask.id + '/steer', {id:crypto.randomUUID(),body})
  // Other work still ends, on a busy computer seconds later, and reads the state again.
  await clients[1].pushes.hold()
  clients[1].reads = []
  const from = Date.now()
  await send('Stream private samples')
  await preview.filter({hasText:'Private sample 8'}).waitFor()
  assert.equal(new URL(phone.url()).searchParams.get('conversation'), run.conversation_id)
  assert.deepEqual(clients[1].reads.map(r => r.about + ' at ' + (r.at - from) + ' ms'), [])
  clients[1].pushes.release()
  await send('finish now')
  await preview.filter({hasText:'Private sample 8'}).waitFor({state:'hidden'})
  await phone.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
  await phone.locator('.threads .item').filter({hasText:'Long running private calculation'}).click()
  assert.equal(await draft.inputValue(), 'Keep this draft')
  const environments = base + '/environments'
  const active = (await api(local, environments)).environments.find(item => item.active)
  clients[0].frames = []
  const machines = desktop.waitForResponse(response => {
    const url = new URL(response.url())
    return url.pathname === '/api/state' && url.searchParams.get('about')?.split(',').includes('machines')
  })
  await api(local, environments, {
    action: 'configure', id: active.id, revision: active.settings_revision, verify: 'echo example', packs: active.packs, activate: true,
  })
  await machines
  assert(clients[0].frames.some(frame => {
    if (!String(frame).startsWith('{')) return false
    const change = JSON.parse(frame)
    return change.project === project && change.about === 'machines'
  }))
  console.log('✓ An environment edit sends the event the box queue and jobs hear')

  assert.deepEqual(issues, [])
  console.log('✓ Inbox preview of another active chat and preserved draft after reconnect')
} finally {
  await Promise.all([browser.close(), ...servers.map(server => server.close())])
}
