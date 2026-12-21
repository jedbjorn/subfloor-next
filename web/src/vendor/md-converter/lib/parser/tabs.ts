import type Token from 'markdown-it/lib/token.mjs';
import type { Tab } from './types';

export function slugify(text: string): string {
	const base = text
		.toLowerCase()
		.trim()
		.replace(/[^a-z0-9]+/g, '-')
		.replace(/^-|-$/g, '');
	return base || 'tab';
}

export interface SplitResult {
	docTitle: string | null;
	tabs: Tab[];
}

/**
 * Walk the token stream and split into per-tab token sub-streams.
 *
 * Rules:
 * - First top-level H1 (if any) is captured as docTitle; its tokens are dropped from output
 * - Each top-level H2 opens a new tab; nested headings stay inside their block
 * - Retain preambles and additional H1 headings for ordinary project documents.
 * - If no H2 ever appears, a single default tab carries all remaining tokens
 */
export function splitTabs(tokens: Token[], bodyLine = 0): SplitResult {
	let docTitle: string | null = null;
	const tabs: Tab[] = [];
	const preamble: Tab = { heading: '', slug: 'main', tokens: [] };
	let currentTab = preamble;
	const nextSuffix = new Map<string, number>();

	// Slugs are both DOM ids and Svelte keys. A generated suffix can itself
	// collide with an explicit heading (e.g. "Notes", "Notes 1", "Notes").
	function uniqueSlug(heading: string): string {
		const base = slugify(heading);
		let slug = base;
		let suffix = nextSuffix.get(base) ?? 1;
		while (nextSuffix.has(slug)) slug = `${base}-${suffix++}`;
		nextSuffix.set(base, suffix);
		nextSuffix.set(slug, 1);
		return slug;
	}

	for (let i = 0; i < tokens.length; i++) {
		const t = tokens[i];

		if (t.level === 0 && t.type === 'heading_open' && t.tag === 'h1' && docTitle === null) {
			const inline = tokens[i + 1];
			if (inline?.type === 'inline') docTitle = inline.content;
			i += 2; // skip open + inline + close
			continue;
		}

		if (t.level === 0 && t.type === 'heading_open' && t.tag === 'h2') {
			const inline = tokens[i + 1];
			const heading = inline?.type === 'inline' ? inline.content : '';
			currentTab = {
				heading,
				slug: uniqueSlug(heading),
				tokens: [],
				sourceLine: bodyLine + (t.map?.[0] ?? 0)
			};
			tabs.push(currentTab);
			i += 2;
			continue;
		}

		currentTab.tokens.push(t);
	}

	if (tabs.length === 0 || preamble.tokens.length) {
		preamble.slug = uniqueSlug('main');
		tabs.unshift(preamble);
	}
	return { docTitle, tabs };
}
