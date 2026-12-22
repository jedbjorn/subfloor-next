// For integration.py's disposable Serve proxy port only.
import { once } from 'node:events'
import { readFileSync } from 'node:fs'
import http from 'node:http'

// The proxy port the server stored next to its state, in the file `portFile`.
export function proxyPort(portFile) {
  return Number(readFileSync(portFile, 'utf8').trim())
}

// Simulate Serve for HTTP and real WebSocket upgrades, with a fixed identity
// per browser. The browser has no control over forwarded identity headers.
export async function serve(portFile, host, login, servers) {
  const port = proxyPort(portFile)
  const upgrades = new Set()
  const requests = new Set()
  const agent = new http.Agent({ keepAlive: true })
  function track(socket) {
    upgrades.add(socket)
    socket.once('close', () => upgrades.delete(socket))
  }
  function forward(req) {
    const upstream = http.request({ host: '127.0.0.1', port, path: req.url, method: req.method, agent,
      headers: { ...req.headers, host, 'x-forwarded-host': host, origin: 'https://' + host, 'tailscale-user-login': login, 'x-forwarded-for': '100.64.0.50' } })
    requests.add(upstream)
    upstream.once('close', () => requests.delete(upstream))
    return upstream
  }
  const proxy = http.createServer((req, res) => {
    const upstream = forward(req)
    // Piping alone does not cancel the upstream request when the browser
    // abandons a response or leaves a request body unfinished.
    req.once('close', () => { if (!req.complete) upstream.destroy() })
    req.on('error', () => upstream.destroy())
    res.once('close', () => { if (!res.writableFinished) upstream.destroy() })
    res.on('error', () => upstream.destroy())
    upstream.on('error', () => res.destroy())
    upstream.on('response', page => {
      if (res.destroyed) return page.destroy()
      page.on('error', () => res.destroy())
      res.writeHead(page.statusCode, page.headers)
      page.pipe(res)
    })
    req.pipe(upstream)
  })
  proxy.on('upgrade', (req, stream, head) => {
    track(stream)
    const upstream = forward(req)
    stream.once('close', () => upstream.destroy())
    stream.on('error', () => upstream.destroy())
    upstream.on('error', () => stream.destroy())
    upstream.on('upgrade', (reply, socket, extra) => {
      if (stream.destroyed) return socket.destroy()
      track(socket)
      stream.once('close', () => socket.destroy())
      socket.once('close', () => stream.destroy())
      stream.on('error', () => socket.destroy())
      socket.on('error', () => stream.destroy())
      stream.write('HTTP/1.1 101 Switching Protocols\r\n')
      for (const [key, value] of Object.entries(reply.headers)) stream.write(key + ': ' + value + '\r\n')
      stream.write('\r\n')
      stream.write(extra)
      socket.write(head)
      stream.pipe(socket).pipe(stream)
    })
    upstream.on('response', page => {
      page.destroy()
      stream.destroy()
    })
    upstream.end()
  })
  proxy.listen(0, '127.0.0.1')
  await once(proxy, 'listening')
  // server.close() does not close upgraded or outgoing connections. Cancel
  // both directions, including handshakes and requests still awaiting data.
  let closing
  servers.push({ close() {
    if (closing) return closing
    closing = new Promise(resolve => proxy.close(resolve))
    for (const request of requests) request.destroy()
    for (const socket of upgrades) socket.destroy()
    agent.destroy()
    proxy.closeAllConnections()
    return closing
  } })
  return 'http://127.0.0.1:' + proxy.address().port
}
