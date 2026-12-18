<script lang="ts">
	import Icon from './Icon.svelte';

	let {
		value = $bindable(''),
		id,
		label,
		placeholder,
		disabled = false,
		oninput
	}: {
		value: string;
		id?: string;
		/** Names the field for screen readers when no visible label points at id. */
		label?: string;
		placeholder?: string;
		disabled?: boolean;
		oninput?: (value: string) => void;
	} = $props();

	let reveal = $state(false);
</script>

<span class="secret">
	<input
		{id}
		class="input"
		type={reveal ? 'text' : 'password'}
		autocomplete="off"
		spellcheck="false"
		aria-label={label}
		{placeholder}
		{disabled}
		bind:value
		oninput={(e) => oninput?.(e.currentTarget.value)}
	/>
	<button
		type="button"
		class="icon-btn"
		aria-label={reveal ? 'Hide' : 'Show'}
		aria-pressed={reveal}
		onclick={() => (reveal = !reveal)}
	>
		<Icon name={reveal ? 'eye-off' : 'eye'} size={18} />
	</button>
</span>

<style>
	.secret {
		display: flex;
		align-items: center;
		gap: 4px;
		width: 100%;
		min-width: 0;
	}
	.input {
		flex: 1;
		min-width: 0;
	}
</style>
