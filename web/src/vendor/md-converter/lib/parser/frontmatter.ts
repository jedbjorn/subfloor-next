import yaml from 'js-yaml';
import type { Frontmatter } from './types';

export interface FrontmatterResult {
	frontmatter: Frontmatter;
	body: string;
	/** A front matter block was there but is not a YAML mapping, so it stays in the body. */
	malformed?: boolean;
}

const FM_RE = /^\uFEFF?---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/;

export function extractFrontmatter(source: string): FrontmatterResult {
	const match = source.match(FM_RE);
	// A Subfloor document can be ordinary Markdown with no metadata.
	const plain = { frontmatter: { title: '', tags: [] }, body: source };
	if (!match) return plain;
	let data: Record<string, unknown>;
	try {
		data = yaml.load(match[1]) as Record<string, unknown>;
	} catch {
		return { ...plain, malformed: true };
	}
	if (!data || typeof data !== 'object' || Array.isArray(data)) return { ...plain, malformed: true };
	const body = source.slice(match[0].length);
	const frontmatter: Frontmatter = {
		title: typeof data.title === 'string' ? data.title : '',
		tags: Array.isArray(data.tags) ? data.tags.filter((t) => typeof t === 'string') : []
	};
	if (typeof data.date === 'string') frontmatter.date = data.date;
	else if (data.date instanceof Date) frontmatter.date = data.date.toISOString().slice(0, 10);
	if (typeof data.project === 'string') frontmatter.project = data.project;
	if (typeof data.purpose === 'string') frontmatter.purpose = data.purpose;

	return { frontmatter, body };
}
