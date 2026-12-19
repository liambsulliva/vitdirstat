<script lang="ts">
	import type { Snippet } from 'svelte';
	import { app } from '../lib/app.svelte';

	interface PanelProps {
		label: string;
		width?: number;
		isFull?: boolean;
		isSquare?: boolean;
		/** False for screens that must not close on a stray tap, such as progress. */
		isDismissable?: boolean;
		children: Snippet;
	}

	let {
		label,
		width = 480,
		isFull = false,
		isSquare = false,
		isDismissable = true,
		children
	}: PanelProps = $props();
</script>

<div class="absolute inset-0 z-40 {isFull ? 'bg-bg' : 'bg-bg/70'}" role="presentation">
	{#if isDismissable}
		<button
			class="absolute inset-0 cursor-default"
			aria-label="Close"
			onclick={() => app.closeOverlay()}
		></button>
	{/if}
	<div
		class="absolute flex flex-col border-line bg-bg {isFull
			? 'inset-0'
			: 'top-1/2 left-1/2 max-h-[496px] -translate-x-1/2 -translate-y-1/2 border'}"
		style={isFull ? '' : `width: ${width}px;${isSquare ? ` height: ${width}px` : ''}`}
		role="dialog"
		aria-modal="true"
		aria-label={label}
	>
		{@render children()}
	</div>
</div>
