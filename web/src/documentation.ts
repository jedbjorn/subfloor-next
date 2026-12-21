import site from '../../docs/site-url.txt?raw'
import targets from 'virtual:help-targets'
import { documentationUrl } from './documentation-url'

export const docsUrl = (path: string) => documentationUrl(site.trim(), path)

// Old conversations and stored project documents can reference local help paths.
// Resolve only the headings in the shipped documentation index.
export const helpLinks = new Map(Array.from(targets, path => [path, docsUrl(path.slice(1))]))
