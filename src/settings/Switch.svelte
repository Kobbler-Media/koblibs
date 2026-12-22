<script lang="ts">
	let {
		checked,
		label,
		disabled = false,
		onchange,
		id
	}: {
		checked: boolean;
		label: string;
		disabled?: boolean;
		onchange: (v: boolean) => void;
		id?: string;
	} = $props();
</script>

<button
	{id}
	type="button"
	role="switch"
	aria-checked={checked}
	aria-label={label}
	class={['switch', { on: checked }]}
	{disabled}
	onclick={() => onchange(!checked)}
>
	<span class="knob"></span>
</button>

<style>
	.switch {
		position: relative;
		flex: none;
		width: 52px;
		height: 32px;
		border-radius: var(--pill);
		background: var(--elev3);
		border: 1px solid var(--line);
		transition: background 0.15s;
		/* 44px hit area around a 32px track */
		margin: 6px 0;
	}
	.switch::before {
		content: '';
		position: absolute;
		inset: -7px -2px;
	}
	.knob {
		position: absolute;
		top: 3px;
		left: 3px;
		width: 24px;
		height: 24px;
		border-radius: 50%;
		background: var(--text-md);
		transition:
			transform 0.15s var(--ease),
			background 0.15s;
	}
	.on {
		background: var(--action);
		border-color: var(--action);
	}
	.on .knob {
		transform: translateX(20px);
		background: var(--on-action);
	}
	.switch:disabled {
		opacity: 0.5;
		cursor: default;
	}
</style>
