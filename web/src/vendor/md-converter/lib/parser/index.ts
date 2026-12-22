import MarkdownIt from 'markdown-it';
import type Token from 'markdown-it/lib/token.mjs';
import { extractFrontmatter } from './frontmatter';
import { calloutsPlugin } from './plugins/callouts';
import { statsPlugin } from './plugins/stats';
import { linearPlugin } from './plugins/linear';
import { tasksPlugin } from './plugins/tasks';
import { splitTabs } from './tabs';
import type { IR } from './types';

export function createParser(): MarkdownIt {
	const md = new MarkdownIt({
		html: false,
		linkify: true,
		typographer: false,
		breaks: false
	});
	md.use(calloutsPlugin);
	md.use(statsPlugin);
	md.use(linearPlugin);
	md.use(tasksPlugin);
	return md;
}

const sharedParser = createParser();

// A fence's closing line is the last line of its map. Markdown-it keeps an
// unclosed fence open to the end of its container instead.
function closed(token: Token, lines: string[]): boolean {
	const [start, end] = token.map ?? [0, 0];
	if (end - 1 <= start) return false;
	const last = (lines[end - 1] ?? '').replace(/^[\s>]*/, '').trimEnd();
	const char = token.markup[0];
	return last.length >= token.markup.length && [...last].every((c) => c === char);
}

/** What converts differently from how it was written, in the converter's own terms. */
function problems(malformed: boolean, tokens: Token[], body: string): string[] {
	const found: string[] = [];
	if (malformed) found.push('Its front matter is not a YAML mapping, so it shows as text.');
	const lines = body.split(/\r?\n/);
	const fences = tokens.filter((t) => t.markup && /^(`{3,}|~{3,})$/.test(t.markup) && t.map);
	if (fences.some((t) => !closed(t, lines)))
		found.push('A code fence never closes, so everything after it shows as code.');
	if (tokens.some((t) => t.type === 'stats_block' && !(t.meta as { cards: unknown[] }).cards.length))
		found.push('A stats block has no :::class1 to :::class4 cards, so it is empty.');
	return found;
}

export function parse(source: string): IR {
	const { frontmatter, body, malformed } = extractFrontmatter(source);
	const tokens = sharedParser.parse(body, {});
	const bodyLine = source.slice(0, source.length - body.length).split('\n').length - 1;
	const { docTitle, tabs } = splitTabs(tokens, bodyLine);
	return {
		frontmatter,
		title: docTitle ?? frontmatter.title,
		tabs,
		problems: problems(!!malformed, tokens, body)
	};
}

export { extractFrontmatter, splitTabs };
export * from './types';
