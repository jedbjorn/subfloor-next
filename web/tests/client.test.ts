import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { active, historyStats, type Output } from '../src/api.ts'
import { parseDiff } from '../src/diff.ts'
import { resolveLink } from '../src/links.ts'
import { documentationUrl } from '../src/documentation-url.ts'

const origin = 'https://app.example'
const proof: Output = {
  id: 'one', name: 'result image.png', kind: 'image', url: '/api/outputs/one',
  expired: false, expires_at: '2034-01-01T00:00:00Z',
  size: 68, kept_at: null, drive_round: null, can_keep: true, deadline_passed: false,
}

test('a guide receipt alone has no history budget or compaction statistics', () => {
  const docs = { section: 'admin#live-drive', source: 'test', bytes: 42 }
  assert.equal(historyStats({ docs }), undefined)
  const history = { turns: 0, compacted: 0, omitted: 0, bytes: 0, budget: 1024,
    native_compacted: false, resumed: false, switched: false, docs }
  assert.equal(historyStats(history), history)
})

test('published files resolve against the outputs of the current run', () => {
  for (const link of [
    'result%20image.png', '.subfloor-outputs/result image.png',
    './.subfloor-outputs/a31bdb9b-e6dc-432b-b331-3c22bffae188/result image.png',
    proof.url, origin + proof.url,
  ]) {
    assert.equal(resolveLink(link, [proof], origin)?.output, proof)
  }
  assert.equal(resolveLink(proof.url, [], origin), undefined)
  assert.equal(resolveLink('result image.png', [], origin), undefined)
  const expired = { ...proof, expired: true, size: 0, can_keep: false, deadline_passed: true }
  assert.equal(resolveLink(proof.url, [expired], origin)?.output, expired)
})

test('links never open unsupported protocols and offsite names stay external', () => {
  for (const link of [
    'file:///result%20image.png', 'javascript:alert(1)', 'data:text/html,test',
    '.subfloor-outputs/unpublished.txt', '/api/outputs/elsewhere', 'http://[', 'bad%path',
  ]) {
    assert.equal(resolveLink(link, [proof], origin), undefined)
  }
  const link = 'https://elsewhere.example/api/outputs/one'
  assert.deepEqual(resolveLink(link, [proof], origin), { external: link })
})

const guide = '/help/delivery.html#live-drive-on-dev'
const project = '53ca0791-2be2-4aa3-850f-aa8c6b8f5e54'
const doc = '3fde8f3c-d375-4524-93b1-934c32d64632'
const feature = 'abe9b9d1-80a6-4716-8ece-05d24aa7be1a'
const stream = '0538426b-204b-41a3-8db6-aacb0845e479'
const conversation = '74c94d85-09f5-4cfb-8000-48b952239861'
const plan = { docs: [{ id: doc }], features: [{ id: feature }], streams: [{ id: stream }] }
const base = readFileSync(new URL('../../docs/site-url.txt', import.meta.url), 'utf8').trim()
const docsUrl = documentationUrl(base, guide.slice(1))
const workspace = { project, help: new Map([[guide, docsUrl]]), plan }
const open = (link: string) => resolveLink(link, [proof], origin, workspace)

test('Markdown links only open shipped sections and records in the current project', () => {
  for (const prefix of ['', origin]) {
    assert.deepEqual(open(prefix + guide), { external: docsUrl })
    assert.deepEqual(open(prefix + '/?tab=chats&output=one'), { output: proof })
    for (const route of ['?tab=docs&doc=' + doc, '?tab=roadmap&feature=' + feature]) {
      const reading = '/' + route + '&project=' + project
      assert.deepEqual(open(route), { reading })
      assert.deepEqual(open(prefix + reading), { reading })
      assert.equal(open(prefix + reading + '&ops=1'), undefined)
    }
    for (const raw of [
      '/help/delivery.html', guide + '?next=1', guide + '-stale', '/help/../' + guide.slice(1),
      '/help/%64elivery.html#live-drive-on-dev', '/help/admin.html#live-drive-on-dev',
      '/api/outputs/elsewhere', '/?ops=1', '/?tab=roadmap&feature=new', '/?tab=chats&output=other',
      '/?tab=docs&doc=' + feature, '/?tab=docs&doc=' + doc + '&project=' + feature,
    ]) assert.equal(open(prefix + raw), undefined, prefix + raw)
  }
  assert.deepEqual(open(docsUrl), { external: docsUrl })
  // The sandboxed converter has no workspace navigation context.
  for (const raw of [guide, '?tab=docs&doc=' + doc, '?tab=chats&output=one']) {
    assert.equal(resolveLink(raw, [proof], origin), undefined)
  }
  assert.equal(open('https://user:pass@elsewhere.example' + guide), undefined)
})

test('copied reading links drop chat, draft and stream context and keep the current project', () => {
  for (const route of ['docs&doc=' + doc, 'roadmap&feature=' + feature]) {
    const reading = '/?tab=' + route + '&project=' + project
    assert.deepEqual(open(origin + reading + '&conversation=' + conversation), { reading })
    assert.deepEqual(open('?tab=' + route + '&stream=unassigned&project=' + project), { reading })
    const [tab, record] = route.split('&')
    assert.deepEqual(open('/?tab=' + tab + '&draft=DEV&stream=' + stream + '&' + record +
      '&context=' + feature + '&project=' + project), { reading })
    assert.deepEqual(open(origin + reading + '&draft=DEV&lane=1&context=' + feature), { reading })
    for (const extra of [
      '&tab=docs', '&' + record, '&project=' + project, '&conversation=unknown', '&stream=' + doc,
      '&conversation=' + conversation + '&draft=DEV', '&draft=OPS', '&context=' + feature,
      '&lane=1', '&draft=ADM&lane=1', '&draft=DEV&lane=0', '&draft=DEV&lane=01',
      '&draft=PLN&lane=3', '&draft=DEV&lane=1&lane=2',
      '&draft=PLN&context=' + doc, '&turn=' + conversation, '&review=' + feature, '&output=one',
      '&outputs=1', '&inbox=1', '&ops=1', '&', '#details',
    ]) assert.equal(open(origin + reading + extra), undefined, extra)
    assert.equal(resolveLink(reading, [], origin, { ...workspace, project: undefined }), undefined)
  }
})

test('proof viewer addresses resolve only within the turn that published the file', () => {
  for (const route of ['chats', 'docs&outputs=1']) {
    const copied = origin + '/?tab=' + route + '&project=' + project + '&conversation=' + conversation + '&output=one'
    assert.deepEqual(open(copied), { output: proof })
    assert.equal(resolveLink(copied, [], origin, workspace), undefined)
    assert.equal(resolveLink(copied, [proof], origin), undefined)
    assert.equal(open(copied.replace(project, feature)), undefined)
    assert.equal(open(copied + '&doc=' + doc), undefined)
    assert.equal(open(copied + '&output=one'), undefined)
    assert.equal(open(copied + '&ops=1'), undefined)
    assert.equal(open('/?tab=' + route + '&output=one&draft=DEV&lane=1'), undefined)
  }
})

test('diff preview counts hunk lines only and preserves deleted and binary files', () => {
  const patch = [
    'diff --git a/first name b/first name', '--- a/first name', '+++ b/first name',
    '@@ -1 +1,2 @@', '--- dash', '+++ plus', '+second',
    'diff --git a/old b/old', 'deleted file mode 100644', '--- a/old', '+++ /dev/null',
    '@@ -1 +0,0 @@', '-old',
    'diff --git a/img b/img', 'Binary files a/img and b/img differ',
  ]
  const files = parseDiff(patch.join('\n'))
  assert.deepEqual(files.map(f => [f.path, f.added, f.removed]), [
    ['first name', 2, 1], ['old', 0, 1], ['img', 0, 0],
  ])
  assert.deepEqual(files.flatMap(f => f.lines.map(l => l.text)), patch)
})

test('cancellable statuses match the runner', () => {
  assert.equal(active('queued'), true)
  assert.equal(active('running'), true)
  assert.equal(active('verified'), false)
  assert.equal(active('blocked'), false)
  assert.equal(active('cancelled'), false)
})

import { chatPreview } from '../src/search.ts'
test('mobile check-ins surface a closing question or a readable lead', () => {
  assert.equal(chatPreview('## Fixed\nSee [this demo](clip.webm) and `add.py`.'), 'Fixed See this demo and add.py.')
  assert.equal(chatPreview('It passed. **Deploy to dev?**'), 'Deploy to dev?')
  assert.equal(chatPreview('Starts here.\n…\n-end of a long response.'), 'Starts here.')
  assert.equal(chatPreview('Starts here.\n…\nial word. Which machine?'), 'Which machine?')
  assert.equal(chatPreview('Starts here.\n…\nial word?'), 'Starts here.')
})


test('documentation destinations preserve section anchors on Pages and private GitHub', () => {
  const pages = 'https://docs.example/site/'
  const github = 'https://github.com/example/project/blob/main/'
  assert.equal(documentationUrl(pages, guide.slice(1)), pages + guide.slice(1))
  assert.equal(documentationUrl(github, guide.slice(1)), github + 'docs/delivery.md#live-drive-on-dev')
  assert.equal(documentationUrl(github, 'guide/index.html'), github + 'docs/README.md')
  assert.equal(documentationUrl(github, 'index.html'), github + 'docs/README.md')
  assert.throws(() => documentationUrl(github, 'help/private.html'))
})
