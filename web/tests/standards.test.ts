import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { parse, type AST } from 'svelte/compiler'

const src = new URL('../src/', import.meta.url)
// The intro-anchored start modal and the always-dark picture viewer deliberately have their own
// shells; the other standards still apply in both files.
const dialogOwners = new Set(['QuickStart.svelte', 'Lightbox.svelte'])
const width = /^(?:(?:min|max)-)?(?:width|inline-size)$/i

function* elements(node: unknown): Generator<AST.RegularElement> {
  if (!node || typeof node !== 'object') return
  if ('type' in node && node.type === 'RegularElement') yield node as AST.RegularElement
  for (const child of Object.values(node)) yield* elements(child)
}

function attribute(element: AST.RegularElement, name: string) {
  const attr = element.attributes.find(a => a.type === 'Attribute' && a.name === name)
  if (attr?.type !== 'Attribute' || attr.value === true) return ''
  const parts = Array.isArray(attr.value) ? attr.value : [attr.value]
  return parts.map(part => part.type === 'Text' ? part.data : literal(part.expression)).join('')
}

function literal(expression: { type: string }) {
  return expression.type === 'Literal' && 'value' in expression && typeof expression.value === 'string'
    ? expression.value : '\0'
}

function markupIssue(element: AST.RegularElement, path: string) {
  if (element.name === 'dialog' && !dialogOwners.has(path)) return 'Use Dialog instead of a bare dialog'
  if (attribute(element, 'class').split(/\s+/).includes('empty')) return 'Use Empty for an empty state'
  if (element.name === 'select') return 'Use Picker instead of a bare select'
  if (element.name === 'table' && !attribute(element, 'class').split(/\s+/).includes('table')) {
    return 'Give the table the shared .table class'
  }
  if (element.name !== 'input') return
  if (attribute(element, 'type').toLowerCase() === 'search' || attribute(element, 'role') === 'searchbox'
    || ['aria-label', 'placeholder'].some(name => /^search\b/i.test(attribute(element, name).trim()))) {
    return 'Use Search instead of a hand-built search input'
  }
}

function targetsDialog(list: AST.CSS.SelectorList, onDialog: boolean): boolean {
  return list.children.some(({ children }) => {
    const subject = children.at(-1)?.selectors ?? []
    if (subject.some(selector => selector.type === 'PseudoElementSelector')) return false
    return subject.some(selector => {
      if (selector.type === 'TypeSelector') return selector.name.toLowerCase() === 'dialog'
      if (selector.type === 'NestingSelector') return onDialog
      return selector.type === 'PseudoClassSelector' && ['global', 'is', 'where'].includes(selector.name)
        && !!selector.args && targetsDialog(selector.args, onDialog)
    })
  })
}

function* dialogWidths(
  rules: (AST.CSS.Atrule | AST.CSS.Rule | AST.CSS.Declaration)[],
  onDialog = false,
): Generator<AST.CSS.Declaration> {
  for (const rule of rules) {
    if (rule.type === 'Atrule' && rule.block) yield* dialogWidths(rule.block.children, onDialog)
    if (rule.type === 'Rule') yield* dialogWidths(rule.block.children, targetsDialog(rule.prelude, onDialog))
    if (rule.type === 'Declaration' && onDialog && width.test(rule.property)) yield rule
  }
}

test('screens use the shared select, search, table, empty state and dialog', () => {
  const issues: string[] = []
  for (const path of readdirSync(src, { recursive: true }).sort()) {
    if (/^(lib[\\/]ui|vendor)[\\/]/.test(path) || !/\.(svelte|css)$/.test(path)) continue
    const code = readFileSync(new URL(path, src), 'utf8')
    const cssOnly = path.endsWith('.css')
    const { fragment, css } = parse(cssOnly ? '<style>' + code + '</style>' : code, { modern: true })
    const report = (offset: number, message: string) => {
      const line = code.slice(0, offset - (cssOnly ? '<style>'.length : 0)).split('\n').length
      issues.push(`${path}:${line}: ${message}`)
    }
    for (const element of elements(fragment)) {
      const issue = markupIssue(element, path)
      if (issue) report(element.start, issue)
    }
    if (!css || dialogOwners.has(path)) continue
    for (const declaration of dialogWidths(css.children)) {
      report(declaration.start, 'Use Dialog sizing props instead of a dialog width rule')
    }
  }
  assert.deepEqual(issues, [], issues.join('\n'))
})
