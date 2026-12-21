import type { Feature, Stream } from './planning'

const common = new Set('a add an and are as at be by can change create do for from how in into is it new of on or our should that the this to update use with'.split(' '))

function words(text: string) {
  return new Set(text.toLowerCase().match(/[\p{L}\p{N}]+/gu)?.filter(word => word.length > 1 && !common.has(word)))
}

// Index just the examples shown in the picker. More cards in a stream do
// not give it more chances to match, and editing a card cannot match itself.
export function streamChoices(streams: Stream[], features: Feature[], editing?: string) {
  const examples = new Map<string, Feature[]>()
  for (const f of features) {
    if (!f.stream_id || f.id === editing || f.status === 'retired') continue
    const list = examples.get(f.stream_id) ?? []
    if (list.length < 2) list.push(f)
    examples.set(f.stream_id, list)
  }
  return streams.map(stream => {
    const cards = examples.get(stream.id) ?? []
    const weights = new Map<string, number>()
    for (const word of words(cards.map(f => f.title).join(' '))) weights.set(word, 1)
    for (const word of words(stream.purpose)) weights.set(word, 2)
    for (const word of words(stream.name)) weights.set(word, 3)
    return { ...stream, cards, weights }
  })
}

export function matchingStreams(choices: ReturnType<typeof streamChoices>, title: string, summary: string) {
  const heading = words(title)
  const terms = words(summary.slice(0, 512))
  for (const word of heading) terms.add(word)
  if (!terms.size) return []
  return choices.map(choice => {
    let score = 0
    for (const word of terms) score += (choice.weights.get(word) ?? 0) * (heading.has(word) ? 2 : 1)
    return { choice, score }
  }).filter(item => item.score > 0).sort((a,b) => b.score - a.score).slice(0,2).map(item => item.choice)
}
