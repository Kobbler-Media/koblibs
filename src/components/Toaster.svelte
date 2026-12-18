<script lang="ts">
	import Icon from './Icon.svelte';
	import { toasts } from '../stores/toasts.svelte';
</script>

<div class="toaster" aria-live="polite">
	{#each toasts.items as t (t.id)}
		<div
			class="toast"
			class:error={t.kind === 'error'}
			role={t.kind === 'error' ? 'alert' : 'status'}
		>
			<span>{t.message}</span>
			{#if t.action}
				<button
					class="act"
					onclick={() => {
						t.action?.run();
						toasts.dismiss(t.id);
					}}
				>
					{t.action.label}
				</button>
			{/if}
			<button class="x" aria-label="Dismiss" onclick={() => toasts.dismiss(t.id)}>
				<Icon name="x" size={16} />
			</button>
		</div>
	{/each}
</div>

<style>
	.toaster {
		position: fixed;
		left: 50%;
		bottom: calc(24px + env(safe-area-inset-bottom, 0px));
		transform: translateX(-50%);
		z-index: var(--z-toast);
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: min(520px, calc(100vw - 24px));
		pointer-events: none;
	}
	.toast {
		pointer-events: auto;
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 10px 10px 10px 16px;
		border-radius: var(--r3);
		background: var(--elev2);
		border: 1px solid var(--line);
		box-shadow: var(--shadow-lift);
		animation: rise 0.18s var(--ease);
	}
	.toast.error {
		border-color: color-mix(in srgb, var(--err) 60%, var(--line));
	}
	.toast span {
		flex: 1;
	}
	.act {
		color: var(--action);
		font-weight: 650;
		padding: 6px 8px;
	}
	.x {
		display: grid;
		place-items: center;
		width: var(--hit);
		height: var(--hit);
		margin: -6px -8px -6px 0;
		border-radius: 50%;
		color: var(--text-lo);
	}
	@keyframes rise {
		from {
			opacity: 0;
			transform: translateY(8px);
		}
	}
	@media (max-width: 700px) {
		.toaster {
			bottom: calc(76px + env(safe-area-inset-bottom, 0px));
		}
	}
</style>
