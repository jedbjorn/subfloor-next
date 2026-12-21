import { mount, unmount } from 'svelte'
import Page from './Page.svelte'
import { convert } from './render'
import type { Options } from './options'
import type { Output } from '../api'

export function show(doc: Document, options: Options, source: string, title: string,
  outputs: Output[], close: () => void, openOutput: (id: string) => void) {
  const page = mount(Page, {
    target: doc.body,
    props: { doc, options, ...convert(source, title, outputs), close, openOutput },
  })
  return () => { void unmount(page) }
}
