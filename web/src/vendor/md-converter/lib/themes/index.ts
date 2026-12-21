import lightBase from '../../themes/light-base.css?raw';
import { themeIds, type ThemeEntry, type ThemeId, type ThemeTokens } from './types';

const styles = import.meta.glob<string>('../../themes/*/styles.css', {
	eager: true,
	query: '?raw',
	import: 'default'
});
// Bundled illustrations must travel with the HTML even when opened from disk.
const artwork = import.meta.glob<string>('../../themes/*/artwork.svg', {
	eager: true,
	query: '?raw',
	import: 'default'
});
const palettes = import.meta.glob<ThemeTokens>('../../themes/*/tokens.json', {
	eager: true,
	import: 'default'
});

// Live preview, diagrams, sidebar defaults and HTML exports share a single palette.
function loadTheme(id: ThemeId): ThemeEntry {
	const dir = `../../themes/${id}`;
	const tokens = palettes[`${dir}/tokens.json`];
	const stylesheets = styles[`${dir}/styles.css`];
	if (!tokens || !stylesheets) throw new Error(`Incomplete theme: ${id}`);
	const svg = artwork[`${dir}/artwork.svg`];
	const variables = Object.entries({
		...tokens.colors,
		...tokens.typography,
		...(svg && { artwork: `url("data:image/svg+xml,${encodeURIComponent(svg)}")` })
	})
		.map(([key, value]) => `--${key}: ${value};`)
		.join('\n');
	const base = ['drafting', 'canopy', 'sorbet', 'riviera'].includes(id) ? lightBase : '';
	return {
		id,
		label: tokens.name,
		tokens,
		// Printed pages use the same typefaces and inks, with their own pagination.
		css: `:root {\n${variables}\n}\n@media screen {\n${base}\n${stylesheets}\n}`
	};
}

export const themes = Object.fromEntries(themeIds.map((id) => [id, loadTheme(id)])) as Record<
	ThemeId,
	ThemeEntry
>;

export function isThemeId(value: string | null | undefined): value is ThemeId {
	return value != null && Object.prototype.hasOwnProperty.call(themes, value);
}

export { themeIds, type ThemeId, type ThemeEntry, type ThemeTokens };
