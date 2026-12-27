import { strict as assert } from 'node:assert'

// Entering an assigned conversation records the private Current pointer.
// A foreground receipt can also be marked seen. Check the exact metadata
// writes so other POSTs still fail the test, including accidental launches.
export function chatMetadata(request) {
  if (request.method() !== 'POST') return false
  const { pathname, search } = new URL(request.url())
  const uuid = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/
  const match = pathname.match(/^\/api\/conversations\/([^/]+)\/(current|seen)$/)
  if (!match || !uuid.test(match[1])) return false
  assert.equal(search, '')
  const data = request.postDataJSON()
  if (match[2] === 'current') assert.deepEqual(data, {})
  else {
    assert.deepEqual(Object.keys(data), ['results'])
    assert(Array.isArray(data.results) && data.results.length > 0 && data.results.length <= 100)
    assert.equal(new Set(data.results).size, data.results.length)
    data.results.forEach(id => assert.match(id, uuid))
  }
  return true
}
