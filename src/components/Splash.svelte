<script lang="ts">
	let {
		logo,
		name,
		unreachable = false,
		onRetry
	}: { logo: string; name: string; unreachable?: boolean; onRetry?: () => unknown } = $props();
	let busy = $state(false);
</script>

<div class="splash" role={unreachable ? 'alert' : 'status'}>
	<img src={logo} alt="" width="72" height="72" class={{ pulse: !unreachable }} />
	{#if unreachable}
		<h1>Can't reach the {name} server</h1>
		<p>It may be restarting or offline. This page will reconnect by itself as soon as it's back.</p>
		<button
			class="btn btn-primary"
			disabled={busy}
			onclick={async () => {
				busy = true;
				await onRetry?.();
				busy = false;
			}}
		>
			{busy ? 'Trying…' : 'Try again now'}
		</button>
	{:else}
		<span class="sr-only">Loading {name}</span>
	{/if}
</div>

<style>
	.splash {
		min-height: 100dvh;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: 16px;
		padding: 24px;
		text-align: center;
	}
	img {
		border-radius: 50%;
	}
	.pulse {
		animation: pulse 1.6s ease-in-out infinite;
	}
	@keyframes pulse {
		50% {
			opacity: 0.45;
			transform: scale(0.96);
		}
	}
	h1 {
		font-size: var(--fs-xl);
	}
	p {
		color: var(--text-md);
		max-width: 420px;
	}
</style>
