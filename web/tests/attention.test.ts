import { test } from 'node:test'
import assert from 'node:assert/strict'
import { devopsLabel, githubNotice, highest, levelLabels, projectLevel, projectSettingsLabel, rollup, serverLabel, type AttentionItem } from '../src/attention.ts'

test('the highest level wins and nothing is neutral', () => {
  assert.equal(highest(), 'none')
  assert.equal(highest(undefined, 'none'), 'none')
  assert.equal(highest('green', 'blue'), 'blue')
  assert.equal(highest('blue', 'amber', 'green'), 'amber')
  assert.equal(highest('amber', 'red', 'blue'), 'red')
  assert.equal(levelLabels.none, 'Nothing to report')
  assert.equal(levelLabels.red, 'Needs attention now')
})

test('project activity maps into the shared levels', () => {
  assert.equal(projectLevel('attention'), 'amber')
  assert.equal(projectLevel('running'), 'blue')
  assert.equal(projectLevel('finished'), 'green')
  assert.equal(projectLevel('idle'), 'none')
  assert.equal(projectLevel(undefined), 'none')
})

test('the drawer rolls up projects and settings', () => {
  const clear = rollup({ a: 'idle', b: 'idle' }, [])
  assert.deepEqual(clear, { drawer: 'none', settings: 'none', areas: { connections: 'none', vault: 'none', research: 'none', server: 'none' },
    activity: { a: 'none', b: 'none' }, projectSettings: {}, projectTokens: {}, projectGithub: {}, server: 'none', exposure: 'none', devops: 'none', evidence: 'none', projectEvidence: {}, projectReleases: {}, leak: 'none' })
  assert.equal(rollup({ a: 'running', b: 'finished' }, []).drawer, 'blue')
  assert.equal(rollup({ a: 'finished' }, []).drawer, 'green')

  const soon: AttentionItem = { area: 'connections', source: 'claude-sign-in', level: 'amber', until: 1 }
  const running = rollup({ a: 'running' }, [soon])
  assert.equal(running.drawer, 'amber')
  assert.equal(running.settings, 'amber')
  assert.deepEqual(running.areas, { connections: 'amber', vault: 'none', research: 'none', server: 'none' })

  const now: AttentionItem = { area: 'vault', source: 'vault-expiry', level: 'red', until: 1 }
  const broken = rollup({ a: 'attention' }, [soon, now])
  assert.equal(broken.drawer, 'red')
  assert.equal(broken.settings, 'red')
  assert.deepEqual(broken.areas, { connections: 'amber', vault: 'red', research: 'none', server: 'none' })

  const paused: AttentionItem = { area: 'research', source: 'research-not-ready', level: 'amber' }
  const waiting = rollup({}, [paused])
  assert.equal(waiting.settings, 'amber')
  assert.equal(waiting.drawer, 'amber')
  assert.deepEqual(waiting.areas, { connections: 'none', vault: 'none', research: 'amber', server: 'none' })
  assert.equal(broken.activity.a, 'amber')
})

test('a test box that needs a look reaches the drawer and Server, not Global settings', () => {
  const look: AttentionItem = { area: 'server', source: 'test-box-changes', level: 'red' }
  const result = rollup({ a: 'idle' }, [look])
  assert.equal(result.server, 'red')
  assert.equal(result.drawer, 'red')
  assert.equal(result.settings, 'none')
})

test('an exposed secret reaches the drawer, never a project token badge', () => {
  const exposed: AttentionItem = { area: 'exposure', source: 'secret-exposed', level: 'red', project: 'a', since: 1 }
  const result = rollup({ a: 'idle' }, [exposed])
  assert.equal(result.exposure, 'red')
  assert.equal(result.drawer, 'red')
  assert.deepEqual(result.projectSettings, {})
  assert.equal(result.settings, 'none')
})

test('project tokens stay with their project, out of Global settings', () => {
  const token: AttentionItem = { area: 'tokens', source: 'vault-expiry', level: 'red', project: 'a' }
  const result = rollup({ a: 'finished', b: 'idle' }, [token, { ...token, level: 'amber' }])
  assert.equal(result.settings, 'none')
  assert.deepEqual(result.areas, { connections: 'none', vault: 'none', research: 'none', server: 'none' })
  assert.deepEqual(result.projectSettings, { a: 'red' })
  assert.deepEqual(result.projectTokens, { a: 'red' })
  assert.deepEqual(result.projectGithub, {})
  assert.equal(result.drawer, 'red')
})

test('GitHub watch items stay with their project and name the cause and since when', () => {
  const down: AttentionItem = { area: 'github', source: 'github-unreachable', level: 'amber', project: 'a', since: 1_800_000_000 }
  const result = rollup({ a: 'running' }, [down])
  assert.equal(result.settings, 'none')
  assert.deepEqual(result.projectGithub, { a: 'amber' })
  assert.deepEqual(result.projectTokens, {})
  assert.deepEqual(result.projectSettings, { a: 'amber' })
  assert.equal(result.drawer, 'amber')
  assert.equal(projectSettingsLabel('a', result), 'GitHub unreachable')
  const time = (ms: number) => ms === 1_800_000_000_000 ? '14:02' : '?'
  assert.equal(githubNotice([down], 'a', time), 'GitHub unreachable since 14:02. Pull requests are read again automatically.')
  assert.equal(githubNotice([down], 'b', time), undefined)
  const lost: AttentionItem = { ...down, source: 'github-access-lost', level: 'red' }
  assert.match(githubNotice([down, lost], 'a', time)!, /^GitHub access lost since 14:02\. /)
  const token: AttentionItem = { area: 'tokens', source: 'vault-expiry', level: 'red', project: 'a' }
  assert.equal(projectSettingsLabel('a', rollup({}, [down, token])), 'Token needs attention now')
  assert.equal(projectSettingsLabel('a', rollup({}, [lost, token])), 'GitHub access lost')
})

test('the Server badge names what needs a look', () => {
  const item = (source: string, level: 'amber' | 'red'): AttentionItem => ({ area: 'server', source, level })
  assert.equal(serverLabel([item('test-box-changes', 'red')]), 'Test box needs a look')
  assert.equal(serverLabel([item('test-box-setup', 'red')]), 'Test box setup needs attention')
  assert.equal(serverLabel([item('addon-update', 'amber')]), 'Add-on needs a look')
  assert.equal(serverLabel([item('addon-download', 'amber'), item('test-box-reset', 'red')]), 'Server needs a look')
  assert.equal(serverLabel([item('server-update', 'amber'), item('addon-update', 'amber')]), 'Add-on needs a look')
  const rolled = rollup({}, [item('addon-install', 'amber')])
  assert.equal(rolled.server, 'amber')
  assert.equal(rolled.settings, 'none')
})

test('a newer server version leads to Global settings → Server, which needs no project', () => {
  const update: AttentionItem = { area: 'server', source: 'server-update', level: 'amber' }
  const result = rollup({}, [update])
  assert.equal(result.server, 'none')
  assert.equal(result.settings, 'amber')
  assert.equal(result.areas.server, 'amber')
  assert.equal(result.drawer, 'amber')
})

test('what waits in DevOps shows on its entry and in the drawer', () => {
  const question: AttentionItem = { area: 'devops', source: 'devops-question', level: 'amber' }
  const levels = rollup({}, [question])
  assert.equal(levels.devops, 'amber')
  assert.equal(levels.drawer, 'amber')
  assert.equal(levels.server, 'none')
  assert.equal(devopsLabel([question]), 'DevOps has a question')
  assert.equal(devopsLabel([question, { ...question, source: 'trust-approval' }]), 'A machine waits for your approval')
})

test('files about to be deleted are a project reminder, not a settings one', () => {
  const due: AttentionItem = { area: 'evidence', source: 'evidence-expiry', level: 'red', until: 1, project: 'a',
    evidence: { feature: 'f', number: 1, title: 'Export', files: 2, bytes: 10 } }
  const levels = rollup({ a: 'idle' }, [due])
  assert.equal(levels.drawer, 'red')
  assert.equal(levels.evidence, 'red')
  assert.deepEqual(levels.projectEvidence, { a: 'red' })
  assert.deepEqual(levels.projectSettings, {})
})

test('an audit shows at its project, and only a leak calls to Check in', () => {
  const audit = (source: string, level: 'green' | 'amber' | 'red'): AttentionItem => ({ area: 'audit', source, level, project: 'a', since: 1 })
  const words = (...items: AttentionItem[]) => {
    const levels = rollup({ a: 'idle' }, items)
    return [levels.drawer, levels.leak, levels.projectSettings.a, levels.projectReleases.a, projectSettingsLabel('a', levels)]
  }
  assert.deepEqual(words(audit('audit-clear', 'green')), ['green', 'none', 'green', 'green', 'Audit found nothing'])
  assert.deepEqual(words(audit('audit-failed', 'amber')), ['amber', 'none', 'amber', 'amber', 'Audit failed'])
  assert.deepEqual(words(audit('public-leak', 'red'), audit('audit-failed', 'amber')), ['red', 'red', 'red', 'red', 'Public leak'])
  // Good news never hides a token that needs attention.
  const token: AttentionItem = { area: 'tokens', source: 'vault-expiry', level: 'amber', project: 'a' }
  assert.deepEqual(words(token, audit('audit-clear', 'green')), ['amber', 'none', 'amber', 'green', 'Rotate a token soon'])
})
