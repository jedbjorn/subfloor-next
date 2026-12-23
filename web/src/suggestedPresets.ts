import type { Role } from './api'
import type { Lead, Preset, Workload } from './models.svelte'

export type Catalog = { id: string; efforts: string[] }[]
export const families = { codex: ['Astra', 'Sol', 'Luna'], claude: ['Opus', 'Sonnet', 'Fable'] } as const
export type Choice = keyof typeof families | 'both'
type Family = typeof families[keyof typeof families][number]
type Target = [Family, 'low' | 'medium' | 'high']
type Workloads = Record<Workload, [Target, Target]>

const development: Workloads = {
  big: [['Astra', 'high'], ['Opus', 'high']],
  medium: [['Sol', 'high'], ['Sonnet', 'high']],
  quick: [['Sol', 'medium'], ['Sonnet', 'medium']],
  question: [['Luna', 'medium'], ['Sonnet', 'low']],
}
const choices: Record<Role, Workloads> = {
  DEV: development,
  ADM: development,
  // With both providers, REV is always of another AI family than DEV.
  REV: {
    big: [['Opus', 'high'], ['Astra', 'medium']],
    medium: [['Sonnet', 'high'], ['Sol', 'high']],
    quick: [['Sonnet', 'medium'], ['Sol', 'medium']],
    question: [['Sonnet', 'medium'], ['Sol', 'medium']],
  },
  PLN: {
    big: [['Fable', 'high'], ['Astra', 'high']],
    medium: [['Opus', 'high'], ['Sol', 'high']],
    quick: [['Sonnet', 'medium'], ['Sol', 'medium']],
    question: development.quick,
  },
}

const versions = new Intl.Collator('en', { numeric: true })

// Match whole family names and numeric releases only. Variants like
// gpt-6.3-astra-preview and unrelated prefixes still allow explicit entry.
export function suggestedIds(catalog: Catalog): Record<Family, string> {
  function latest(family: string) {
    const pattern = new RegExp('^(?:gpt-)?(?:(\\d+(?:\\.\\d+)*)-' + family + '|' + family + '(?:-(\\d+(?:\\.\\d+)*))?)$', 'i')
    let best = '', version = ''
    for (const { id } of catalog) {
      const match = pattern.exec(id)
      if (!match) continue
      const next = match[1] ?? match[2] ?? ''
      if (!best || versions.compare(next, version) > 0) {
        best = id
        version = next
      }
    }
    return best
  }
  return { Astra: latest('Astra'), Sol: latest('Sol'), Luna: latest('Luna'),
    Opus: 'opus', Sonnet: 'sonnet', Fable: 'fable' }
}

const levels = ['none', 'minimal', 'low', 'medium', 'high', 'xhigh']

export function suggest(role: Role, workload: Workload, choice: Choice,
  ids: Record<Family, string>, catalog: Catalog, hostModel: string): Preset {
  function lead([family, effort]: Target): Lead {
    const provider = families.codex.some(f => f === family) ? 'codex' : 'claude'
    const model = ids[family].trim() || null
    const supported = provider === 'codex' && catalog.find(m => m.id === (model ?? hostModel))?.efforts
    if (supported && supported.length && !supported.includes(effort)) {
      // Prefer a lower effort over moving to a higher tier without notice.
      const index = levels.indexOf(effort)
      const nearest = [...levels.slice(0, index).reverse(), ...levels.slice(index + 1)]
      return { provider, model, effort: nearest.find(level => supported.includes(level)) ?? null }
    }
    return { provider, model, effort }
  }
  const [first, second] = choices[role][workload].map(lead)
  const primary = choice === 'both' || choice === first.provider ? first : second
  return { role, workload, ...primary, fallback: choice === 'both' ? { ...second, allow_unknown: false } : null }
}
