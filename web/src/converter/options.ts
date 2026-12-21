import { themeIds, type ThemeId } from '../vendor/md-converter/lib/themes/types'

export type Profile = 'doc' | 'deck'
export type Options = { profile: Profile; style: ThemeId }
export type Source = { document_id: string; revision: number } | { output_id: string }

export const profiles = [
  { id: 'doc', label: 'Document' },
  { id: 'deck', label: 'Deck' },
] as const

// Only palette names are needed on startup. Load the renderer and CSS on demand.
const names = import.meta.glob<string>('../vendor/md-converter/themes/*/tokens.json', {
  import: 'name', eager: true,
})
export const styles = themeIds.map(id => ({
  id, label: names[`../vendor/md-converter/themes/${id}/tokens.json`],
}))
