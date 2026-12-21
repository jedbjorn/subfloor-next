<script lang="ts">
	import { dialStyle, wrapSlide } from './navigation';
	import type { IR } from '../parser/types';
	interface Props {
		ir: IR;
		bodies: ((node: Element) => void)[];
		// Bindable so the parent can observe the active slide (parity with DocLayout's
		// activeSlug — e.g. to coordinate re-renders). Defaults to the first slide.
		active?: number;
	}

	let { ir, bodies, active = $bindable(0) }: Props = $props();

	const slides = $derived(
		ir.tabs.map((t, i) => ({
			slug: t.slug,
			heading: t.heading,
			label: t.heading || `Slide ${i + 1}`,
			body: bodies[i]
		}))
	);

	// Keep `active` in range if the doc (and thus slide count) changes underneath us.
	$effect(() => {
		if (active > slides.length - 1) active = Math.max(0, slides.length - 1);
	});

	function go(index: number) {
		active = wrapSlide(index, slides.length);
	}

	const pct = $derived(slides.length ? ((active + 1) / slides.length) * 100 : 0);
	const pad = (n: number) => String(n).padStart(2, '0');
</script>

<div class="deck-root">
	<div class="deck-progress" style:width="{pct}%"></div>

	<div class="deck">
		{#each slides as slide, i (i)}
			<section class={['slide', {active: i === active}]} id={slide.slug} data-slide={i}>
				<div class="slide-inner">
					<div class="deck-head">
						{#if ir.title}<div class="deck-brand">{ir.title}</div>{/if}
						{#if slide.heading}<h2 class="deck-heading">{slide.heading}</h2>{/if}
					</div>
					<div class="deck-body" {@attach slide.body}></div>
				</div>
			</section>
		{/each}
	</div>

	<button class="deck-arrow prev" onclick={() => go(active - 1)} aria-label="Previous slide"
		>‹</button
	>
	<button class="deck-arrow next" onclick={() => go(active + 1)} aria-label="Next slide">›</button>

	<div class="deck-dock-wrap">
		<div class="deck-dock" role="group" aria-label="Slide navigation">
			{#each slides as slide, i (i)}
				<button
					class={['deck-dock-item', {active: i === active}]}
					style={dialStyle(i, active, slides.length)}
					onclick={() => go(i)}
					aria-current={i === active}
					tabindex={i === active ? 0 : -1}
					aria-label="Go to slide {i + 1}: {slide.label}"
					title={slide.label}
				>
					<span class="deck-dock-num">{i + 1}</span>
					<span class="deck-dock-label">{slide.label}</span>
				</button>
			{/each}
		</div>
	</div>

	<div class="deck-counter">{pad(active + 1)} / {pad(slides.length)}</div>
</div>
