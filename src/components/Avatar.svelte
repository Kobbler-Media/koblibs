<script lang="ts">
	let { name, src, size = 40 }: { name: string; src?: string | null; size?: number } = $props();
	let failed = $state(false);
	const initial = $derived((name || '?').trim().charAt(0).toUpperCase());
	const hue = $derived([...name].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 360, 210));
</script>

<span
	class="avatar"
	style:width="{size}px"
	style:height="{size}px"
	style:--h={hue}
	style:font-size="{size * 0.4}px"
>
	{#if src && !failed}
		<img {src} alt="" onerror={() => (failed = true)} />
	{:else}
		{initial}
	{/if}
</span>

<style>
	.avatar {
		display: inline-grid;
		place-items: center;
		flex: none;
		border-radius: 50%;
		overflow: hidden;
		font-weight: 650;
		color: var(--on-action);
		background: oklch(0.72 0.11 var(--h));
	}
	img {
		width: 100%;
		height: 100%;
		object-fit: cover;
	}
</style>
