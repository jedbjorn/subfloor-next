export function wrapSlide(index: number, count: number) {
	return count ? ((index % count) + count) % count : 0;
}

export function navigationIndex(event: KeyboardEvent, deck: boolean, active: number, count: number) {
	if (
		count < 2 ||
		event.defaultPrevented ||
		event.altKey ||
		event.ctrlKey ||
		event.metaKey ||
		event.shiftKey
	)
		return;
	const target = event.target as Element | null;
	if (target?.closest?.('input, select, textarea, video, audio, [contenteditable], .ss-panel'))
		return;
	if (event.key === ' ' && target?.closest?.('button, a, summary, [role="button"]')) return;

	let next;
	if (event.key === 'Home') next = 0;
	else if (event.key === 'End') next = count - 1;
	else if (deck) {
		if (event.key === 'ArrowRight' || event.key === ' ') next = wrapSlide(active + 1, count);
		if (event.key === 'ArrowLeft') next = wrapSlide(active - 1, count);
	} else {
		if (event.key === 'ArrowDown' || event.key === 'PageDown')
			next = Math.min(active + 1, count - 1);
		if (event.key === 'ArrowUp' || event.key === 'PageUp') next = Math.max(active - 1, 0);
	}
	if (next !== undefined) event.preventDefault();
	return next;
}

/** Position dock items by circular distance. @param {number} index @param {number} active @param {number} count */
export function dialStyle(index: number, active: number, count: number) {
	const neighbors = 4;
	let distance = index - active;
	if (distance > count / 2) distance -= count;
	if (distance < -count / 2) distance += count;
	const steps = Math.abs(distance);
	const scale = Math.max(0.6, 1 - steps * 0.08);
	const opacity = Math.max(0, 1 - steps / (neighbors + 1));
	return `transform: translateX(calc(-50% + ${distance * 60}px)) scale(${scale}); opacity: ${opacity}; z-index: ${100 - steps}; pointer-events: ${opacity ? 'auto' : 'none'};`;
}
