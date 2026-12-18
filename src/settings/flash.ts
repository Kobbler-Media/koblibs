/** Scrolls a ?find= target into view and briefly highlights it (the .find-flash
 *  style lives in base.css). Returns a cleanup for the highlight timer. */
export function flash(el: HTMLElement): () => void {
	el.scrollIntoView({
		behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth',
		block: 'center'
	});
	el.classList.add('find-flash');
	if (el.dataset.field)
		el.querySelector<HTMLElement>('input, select, button')?.focus({ preventScroll: true });
	const timer = setTimeout(() => el.classList.remove('find-flash'), 2500);
	return () => clearTimeout(timer);
}
