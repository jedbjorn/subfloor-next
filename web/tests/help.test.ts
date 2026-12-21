import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { parse, type AST } from 'svelte/compiler'
import { buildHelp, helpSections } from '../build-help.mjs'

const { assets } = buildHelp()
const src = new URL('../src/', import.meta.url)

function* helpLinks(node: unknown): Generator<AST.Component> {
  if (!node || typeof node !== 'object') return
  if ('type' in node && node.type === 'Component' && 'name' in node && node.name === 'HelpLink') {
    yield node as AST.Component
  }
  for (const child of Object.values(node)) yield* helpLinks(child)
}

function targets(component: AST.Component, key: string) {
  const prop = component.attributes.find(a => a.type === 'Attribute' && a.name === key)
  // A link without a section opens the whole page.
  if (!prop && key === 'section') return ['']
  assert(prop?.type === 'Attribute' && prop.value !== true)
  const value = prop.value
  if (Array.isArray(value)) {
    assert(value.length === 1 && value[0].type === 'Text')
    return [value[0].data]
  }
  const expr = value.expression
  const branches = expr.type === 'ConditionalExpression' ? [expr.consequent, expr.alternate] : [expr]
  return branches.map(branch => {
    assert(branch.type === 'Literal' && typeof branch.value === 'string', 'Check all new dynamic help targets')
    return branch.value
  })
}

test('every HelpLink and its conditional choices lead to shipped headings', t => {
  const links = new Set<string>()
  let count = 0
  for (const path of readdirSync(src, { recursive: true })) {
    if (!path.endsWith('.svelte')) continue
    const code = readFileSync(new URL(path, src), 'utf8')
    if (!code.includes('HelpLink')) continue
    for (const component of helpLinks(parse(code, { modern: true }).fragment)) {
      count++
      for (const page of targets(component, 'page')) for (const section of targets(component, 'section')) {
        const target = page + '.html' + (section ? '#' + section : '')
        assert(section ? assets.get(page + '.html')?.includes('id="' + section + '"') : assets.has(page + '.html'), path + ' → ' + target)
        links.add(target)
      }
    }
  }
  assert(links.has('tailscale.html#1-set-up-access-in-tailscale'))
  assert(links.has('tailscale.html#let-devops-enroll-a-trusted-dev-machine'))
  // Help links belong beside multistep setup only. Ask DevOps or ADM for the rest.
  assert(count <= 14, count + ' help links')
  t.diagnostic(count + ' controls, ' + links.size + ' distinct destinations')
})

test('static help keeps sections navigable and loads only local reading assets', () => {
  const index = helpSections()
  for (const [file, html] of assets) {
    if (!file.endsWith('.html')) continue
    for (const id of Object.keys(index[file.slice(0, -5)])) {
      assert(html.includes('id="' + id + '"'))
      assert(html.includes('href="' + file + '#' + id + '"'))
    }
    assert.match(html, /default-src 'none'; script-src 'self'; style-src 'self'/)
    assert.doesNotMatch(html, /<iframe|<form|<style|<script(?! defer src="script\.js">)|\son\w+=["']/i)
    for (const [, path] of html.matchAll(/\b(?:src|href)="([^"]+)"/g)) {
      if (path.startsWith('https://')) {
        assert(html.includes('href="' + path + '" target="_blank" rel="noopener noreferrer"'))
        continue
      }
      if (['../guide/index.html', '../mark.svg'].includes(path)) continue
      const [page, id] = path.split('#')
      const target = assets.get(page || file)
      assert(target && (!id || target.includes('id="' + id + '"')), file + ' → ' + path)
    }
  }
})
