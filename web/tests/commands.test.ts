import { test } from 'node:test'
import assert from 'node:assert/strict'
import { commandHints, commandLabel, commandModes } from '../src/commands.ts'

test('offers exactly two modes with a one-line hint each', () => {
  assert.deepEqual(commandModes.map(m => m.label), ['Approve for me', 'Full access'])
  for (const m of commandModes) assert.ok(!commandHints[m.value].includes('\n'))
})

test('names the mode on a run and says when a YOLO sprint forced it', () => {
  assert.equal(commandLabel({ mode: 'approve', source: 'server' }), 'Approve for me')
  assert.equal(commandLabel({ mode: 'full', source: 'project' }), 'Full access')
  assert.equal(commandLabel({ mode: 'full', source: 'yolo' }), 'Full access · YOLO sprint')
  assert.equal(commandLabel(null), '')
})
