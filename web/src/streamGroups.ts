import { streamLabel } from './references.ts'

type Stream = { id: string; number: number; name: string }

/** One group of a list read by stream. `stream` is set when the group is a single stream. */
export interface StreamGroup<T, S extends Stream = Stream> {
  key: string
  stream?: S
  items: T[]
}

/** The stream filter's own value for work that has no stream. */
export const unassigned = 'unassigned'
/** A record linked to features in more than one stream is listed once, here. */
export const several = 'several'

// Roadmap, Flags and Decisions read the same way: streams by number, then what spans several,
// then what has none. A record keeps the place it had in `items` inside its group, so sort first.
// `streamsOf` answers with one stream id, several, or nothing. Ids of unknown streams count as none.
export function groupByStream<T, S extends Stream>(items: T[], streams: S[],
  streamsOf: (item: T) => string | null | undefined | Iterable<string>): StreamGroup<T, S>[] {
  const known = new Map(streams.map(stream => [stream.id, stream]))
  const groups = new Map<string, StreamGroup<T, S>>()
  for (const item of items) {
    const answer = streamsOf(item)
    const ids = new Set(typeof answer === 'string' ? [answer] : answer ?? [])
    const found = [...ids].filter(id => known.has(id))
    const key = found.length > 1 ? several : found[0] ?? unassigned
    const group = groups.get(key) ?? { key, stream: known.get(key), items: [] }
    group.items.push(item)
    groups.set(key, group)
  }
  const place = ({ key, stream }: StreamGroup<T, S>) => stream ? 0 : key === several ? 1 : 2
  return [...groups.values()].sort((a, b) =>
    place(a) - place(b) || (a.stream?.number ?? 0) - (b.stream?.number ?? 0))
}

export function groupLabel({ key, stream }: StreamGroup<unknown>) {
  return stream ? streamLabel(stream) : key === several ? 'Several streams' : 'Unassigned'
}

// A label is there to tell groups apart. A single group goes without one when the page already
// says what it is: nothing shown has a stream, or the stream filter names it.
export function labelled(groups: StreamGroup<unknown>[], filter?: string) {
  if (groups.length !== 1) return groups.length > 1
  return groups[0].key !== unassigned && groups[0].key !== filter
}
