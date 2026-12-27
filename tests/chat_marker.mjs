import { strict as assert } from 'node:assert'

// Entering an assigned conversation records the private Current pointer.
// Only this exact metadata write is allowed beside the actions under test.
export function currentMarker(request) {
  if (request.method() !== 'POST') return false
  const { pathname, search } = new URL(request.url())
  if (!/^\/api\/conversations\/[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\/current$/.test(pathname)) return false
  assert.equal(search, '')
  assert.deepEqual(request.postDataJSON(), {})
  return true
}
