// Run only against integration.py's disposable Serve socket and fake provider.
import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import { serve } from './serve.mjs'
import { pushes } from './pushes.mjs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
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

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const clients = []
const issues = []
async function open(name, href, phone = false) {
  // Listed before the first wait: they open together, and later checks go by this order.
  const client = { name, sockets: 0, frames: [], reads: [] }
  clients.push(client)
  const page = await browser.newPage({ viewport: phone ? {width:390,height:844} : {width:1366,height:850} })
  page.setDefaultTimeout(7500)
  client.pushes = await pushes(page)
  page.on('pageerror', e => issues.push(e.message))
  page.on('websocket', socket => {
    client.sockets++
    socket.on('framereceived', ({payload}) => client.frames.push(payload))
  })
  page.on('response', res => {
    const path = new URL(res.url()).pathname
    if (path === '/api/state') client.reads.push({ at: Date.now(), about: new URL(res.url()).searchParams.get('about') })
  })
  await page.goto(href)
  await page.getByRole('navigation').waitFor()
  return page
}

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
  for (const c of clients) { await c.pushes.settled(); c.reads = []; c.frames = [] }
  await api(local, base + '/docs', {title:'Published calculation',kind:'doc',body:'Shared notes'})
  await shared.getByText(/^Doc #\d+ · Published calculation$/).first().waitFor()
  assert.doesNotMatch(await shared.locator('body').innerText(), /Private sample|Include tax/)
  assert.doesNotMatch(await separate.locator('body').innerText(), /Published calculation/)
  // A Doc is read as the project's row and its records, without a chat or a card.
  assert.deepEqual(changes(clients[2]), [{project, about:'records'}])
  assert.deepEqual(clients[2].reads.map(r => r.about), ['records'])
  assert.deepEqual(clients[3].frames, [])
  console.log('✓ Private activity on both devices, drafts, steering and shared Docs')

  const first = await api(local, base + '/runs', {kind:'build',prompt:'In front of teammate'})
  const second = await api(teammate, base + '/runs', {kind:'build',prompt:'Long running teammate task'})
  await shared.getByRole('button',{name:'Sprints',exact:true}).click()
  const card = shared.locator('.board article').filter({hasText:'Long running teammate task'})
  // Solo: both wait for the running Ask. Ahead counts the earlier waiting Build only.
  await card.getByText(/1 ahead/).waitFor()
  await card.getByText("Waiting for DEV's current turn").waitFor()
  // Another person hears that the queue moved. Not where, and a teammate not whose chat it was.
  for (const frame of changes(clients[3])) assert.deepEqual(frame, {about:'queue', chats:[]})
  assert(clients[3].frames.length > 0)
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
  console.log('✓ Queue across logins, completion, revoked active chat and last membership removal')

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
  assert.deepEqual(issues, [])
  console.log('✓ Inbox preview of another active chat and preserved draft after reconnect')
} finally {
  await Promise.all([browser.close(), ...servers.map(server => server.close())])
}
