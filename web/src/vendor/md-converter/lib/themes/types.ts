export type ThemeMode = 'light' | 'dark';

export function isThemeMode(value: unknown): value is ThemeMode {
	return value === 'light' || value === 'dark';
}

export interface ThemeColors {
	bg: string;
	'bg-2': string;
	'bg-3': string;
	text: string;
	'text-soft': string;
	rule: string;
	'rule-soft': string;
	accent: string;
	class1: string;
	class2: string;
	class3: string;
	class4: string;
}

export interface ThemeTypography {
	'font-display': string;
	'font-body': string;
	'font-mono': string;
}

export interface ThemeTokens {
	name: string;
	/** The mode the style was designed in. Links without `m` open it. */
	mode: ThemeMode;
	palettes: Record<ThemeMode, ThemeColors>;
	typography: ThemeTypography;
}

export const themeIds = [
	'editorial',
	'bauhaus',
	'terminal',
	'atelier',
	'dossier',
	'risograph',
	'almanac',
	'neongrid',
	'manuscript',
	'expose',
	'drafting',
	'canopy',
	'sorbet',
	'riviera'
] as const;
export type ThemeId = (typeof themeIds)[number];

export interface ThemeEntry {
	id: ThemeId;
	label: string;
	tokens: ThemeTokens;
	css: Record<ThemeMode, string>;
}
