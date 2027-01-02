import { until } from './page.mjs'

// What a page reads by itself, apart from what a change on the server makes it read. A page groups
// those changes for up to a second, and on a busy computer they come late: a turn that ends, a chat
// that closes. Call this before the page opens.
const STATE = /\/api\/(state\?|state$|projects\/[^/]+\/plan(?:\?|$))/

export async function detailedPushes(page, forward) {
  let listening = false
  await page.routeWebSocket(/\/api\/events(?:\?|$)/, socket => {
    const host = socket.connectToServer()
    const detailed = new URL(socket.url()).searchParams.get('details') === 'true'
    host.onMessage(frame => {
      if (frame === 'pong' && detailed) listening = true
      if (String(frame).startsWith('{') && forward(JSON.parse(String(frame)))) socket.send(frame)
    })
    host.send('ping')
  })
  return () => until(() => listening, 'the detailed /api/events connection to answer ping', 5000)
}

export async function pushes(page) {
  const reading = new Set()
  let last = 0, held = false, missed = false, socket
  const now = () => last = performance.now()
  const ended = req => { if (reading.delete(req)) now() }
  page.on('request', req => { if (STATE.test(req.url())) reading.add(req) })
  page.on('requestfinished', ended)
  page.on('requestfailed', ended)
  await page.routeWebSocket(/\/api\/events(?:\?|$)/, opened => {
    socket = opened
    const host = opened.connectToServer()
    host.onMessage(frame => {
      // A turn's live text makes the page read nothing.
      if (!String(frame).startsWith('{') || 'live' in JSON.parse(frame)) return opened.send(frame)
      if (held) missed = true
      else {
        now()
        opened.send(frame)
      }
    })
  })
  // Every change the page has heard of is read.
  async function settled() {
    const limit = performance.now() + 30_000
    while (reading.size || performance.now() - last < 1200) {
      if (performance.now() > limit) throw new Error('The page keeps reading its state')
      await new Promise(resolve => setTimeout(resolve, 50))
    }
  }
  return {
    settled,
    send(change) {
      now()
      socket.send(JSON.stringify(change))
    },
    disconnect: () => socket.close(),
    /** From here on every read is the page's own. */
    async hold() {
      held = true
      await settled()
    },
    /** Changes reach the page again, with one refresh for those it missed. */
    release() {
      held = false
      if (missed) {
        now()
        socket.send('refresh')
      }
      missed = false
    },
  }
}
