<script lang="ts">
	import type { Tab } from '../parser/types';
	interface Props {
		body: (node: Element) => void;
		tab: Tab;
		index: number;
		isActive: boolean;
		isFirst: boolean;
	}

	let { tab, index, body, isActive, isFirst }: Props = $props();

	const tabIndex = $derived(String(index + 1).padStart(2, '0'));
</script>

<article
	class={['tab-panel', { active: isActive, 'first-tab': isFirst }]}
	id={tab.slug}
	data-tab={tab.slug}
	data-tab-index={tabIndex}
	{@attach body}
>
	{#if tab.heading}
		<h1 class="doc-tab-heading" data-tab-index={tabIndex}>{tab.heading}</h1>
	{/if}
</article>
