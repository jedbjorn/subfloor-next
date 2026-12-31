import { test } from 'node:test'
import assert from 'node:assert/strict'
import { awaits, inRelease, type Feature } from '../src/planning.ts'

const feature = (more: Partial<Feature>) => ({ status: 'in_progress', ...more }) as Feature

test('a card names its release, and while it is open what of it is in there', () => {
  const release = { version: '1.4.0', parts: ['Import from CSV', 'Column names'] }
  assert.equal(inRelease(feature({})), '')
  assert.equal(inRelease(feature({ release })), 'In release 1.4.0: Import from CSV, Column names')
  assert.equal(inRelease(feature({ release: { version: '1.4.0', parts: [] } })), 'In release 1.4.0')
  assert.equal(inRelease(feature({ status: 'shipped', release })), 'In release 1.4.0')
})

test('a built card waits for a release, and for the person where there is none', () => {
  assert.equal(awaits(feature({ delivered: { built: true } })), 'Ships with the next release')
  assert.equal(awaits(feature({ delivered: { built: true, waits: { text: 'Waits for PR #12, not merged yet' } } })), 'Waits for PR #12, not merged yet')
  assert.equal(awaits(feature({ delivered: {} })), 'Awaiting verification')
})
