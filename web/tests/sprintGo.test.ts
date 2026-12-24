import { test } from 'node:test'
import assert from 'node:assert/strict'
import { matchFeatures, openBlockers, sprintCommand, sprintScope } from '../src/sprintGo.ts'
import type { Project } from '../src/api.ts'
import { emptyPlan, type Feature } from '../src/planning.ts'

const feature = {
  id: 'a59d3c86-6adc-4415-acb7-36b37f91a05d', number: 42, title: 'Validate invoices',
  blockers: [], criteria: 'Show field errors', summary: 'Check the account code', status: 'next',
} as unknown as Feature
const plan = { ...emptyPlan, features: [feature] }
const project = { mode: 'small', name: 'Invoices', dev: 'Local', verify: 'npm test' } as Project

test('a complete command selects by a stable number, UUID or exact title', () => {
  for (const text of [
    'sprint. feature 42. go', 'Sprint feature #42 go', 'sprint. feature #42. go!',
    ' SPRINT   FEATURE  42. GO. ', '/sprint #42', '/sprint #42 go',
    'Sprint feature VALIDATE INVOICES go', 'sprint feature ' + feature.id.toUpperCase() + ' go',
  ]) {
    const command = sprintCommand(text)!
    assert.equal(command.drive, false)
    const scope = sprintScope(command, plan, project)
    assert.equal(scope.issue, undefined, text)
    assert.equal(scope.feature, feature)
  }
  assert.deepEqual(matchFeatures('validate', plan.features), [])
  assert.deepEqual(matchFeatures('1', plan.features), [])
  const other = { ...feature, number: 1, title: 'Validate Invoices' }
  const both = [feature, other]
  assert.deepEqual(matchFeatures('1', both), [other])
  assert.equal(sprintScope(sprintCommand('sprint feature validate invoices go')!, { ...plan, features: both }, project).feature, undefined)
})

test('Live drive must be requested explicitly and configured', () => {
  for (const text of [
    'sprint. feature 42. go with live drive', 'Sprint feature #42 with Live drive go!',
    'sprint feature #42 go. With Live Drive.', '/sprint #42 with live drive',
  ]) {
    const command = sprintCommand(text)!
    assert(command.drive)
    assert.match(sprintScope(command, plan, project).issue!, /Live drive/)
    assert.equal(sprintScope(command, plan, { ...project, live_drive: 'check' }).issue, undefined)
  }
})

test('a command can override saved Live drive in either direction', () => {
  for (const text of ['sprint. feature 42. go without live drive', 'Sprint feature #42 without Live drive go!', '/sprint #42 without live drive']) {
    const command = sprintCommand(text)!
    assert.equal(command.explicitDrive, true)
    assert.equal(command.drive, false)
    assert.equal(sprintScope(command, plan, project).feature, feature)
  }
  assert.equal(sprintCommand('/sprint #42')?.explicitDrive, false)
  assert.equal(sprintCommand('/sprint #42 with live drive')?.explicitDrive, true)
})

test('prose, questions, citations and examples stay in the normal composer', () => {
  for (const text of [
    'How do I sprint?', 'sprint feature 42 go?', 'Tell me about sprint. feature 42. go',
    'sprint. feature 42. go\nThen review the results', 'sprint\nfeature 42\ngo',
    '> sprint. feature 42. go', '"sprint. feature 42. go"', '/sprint #42?',
    'Example: /sprint #42', '/sprints', 'Sprint planning notes', 'sprinting feature 42 go',
  ]) assert.equal(sprintCommand(text), undefined, text)
})

test('missing, unsupported or compound selectors cannot launch or fall through to Ask', () => {
  for (const text of [
    'sprint', 'sprint go', 'sprint. feature. go', 'sprint feature 42', 'sprint feature #42 g',
    '/sprint', '/sprint #', '/sprint #0', '/sprint #42 #1', '/sprint #42 go now',
    'sprint feature #42 and #43 go', 'sprint feature 42 go with deploy',
    'sprint. feature 42. go. sprint. feature 1. go', 'sprint feature 0 go',
  ]) assert(sprintScope(sprintCommand(text)!, plan, project).issue, text)
})

test('stale or invalid settings cannot authorize a different workflow', () => {
  const command = sprintCommand('sprint feature 42 go')!
  for (const override of [{mode: 'solo' as const}, {verify: ''}, {dev_paused: true}])
    assert(sprintScope(command, plan, { ...project, ...override }).issue)
  for (const override of [{ status: 'shipped' as const }, { summary: '🌱'.repeat(8192) }])
    assert(sprintScope(command, { ...plan, features: [{ ...feature, ...override }] }, project).issue)
})

test('open blockers and missing criteria are shown and stop nothing', () => {
  const command = sprintCommand('sprint feature 42 go')!
  const waiting = { ...feature, criteria: ' ', blockers: ['b', 'c'] }
  const others = [{ ...feature, id: 'b', number: 7, title: 'Tax' }, { ...feature, id: 'c', number: 8, status: 'shipped' as const }]
  const full = { ...plan, features: [waiting, ...others] }
  assert.equal(sprintScope(command, full, project).issue, undefined)
  assert.deepEqual(openBlockers(waiting, full), ['Not shipped yet: #7 Tax.'])
})
