<script lang="ts" module>
	// Lucide paths (ISC), inlined: koblibs is consumed by path without its own node_modules in image builds, so it can't import @lucide/svelte.
	const ICONS = {
		x: [['path', { d: 'M18 6 6 18' }], ['path', { d: 'm6 6 12 12' }]],
		'chevron-up': [['path', { d: 'm18 15-6-6-6 6' }]],
		eye: [
			['path', { d: 'M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0' }],
			['circle', { cx: '12', cy: '12', r: '3' }]
		],
		'eye-off': [
			['path', { d: 'M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.8 10.8 0 0 1-1.444 2.49' }],
			['path', { d: 'M14.084 14.158a3 3 0 0 1-4.242-4.242' }],
			['path', { d: 'M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143' }],
			['path', { d: 'm2 2 20 20' }]
		],
		search: [['path', { d: 'm21 21-4.34-4.34' }], ['circle', { cx: '11', cy: '11', r: '8' }]]
	} satisfies Record<string, [string, Record<string, string>][]>;
	export type IconName = keyof typeof ICONS;
</script>

<script lang="ts">
	let { name, size = 24 }: { name: IconName; size?: number } = $props();
</script>

<svg
	xmlns="http://www.w3.org/2000/svg"
	width={size}
	height={size}
	viewBox="0 0 24 24"
	fill="none"
	stroke="currentColor"
	stroke-width="2"
	stroke-linecap="round"
	stroke-linejoin="round"
	aria-hidden="true"
>
	{#each ICONS[name] as [tag, attrs], i (i)}
		<svelte:element this={tag} {...attrs} />
	{/each}
</svg>
