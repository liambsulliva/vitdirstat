<script lang="ts">
	import type { Snippet } from 'svelte';
	import { app } from '../lib/app.svelte';

	interface PanelProps {
		label: string;
		width?: number;
		isFull?: boolean;
		children: Snippet;
	}

	let { label, width = 480, isFull = false, children }: PanelProps = $props();
</script>

<div class="absolute inset-0 z-40 {isFull ? 'bg-bg' : 'bg-bg/70'}" role="presentation">
	<button
		class="absolute inset-0 cursor-default"
		aria-label="Close"
		onclick={() => app.closeOverlay()}
	></button>
	<div
		class="absolute flex flex-col border-line bg-bg {isFull
			? 'inset-0'
			: 'top-1/2 left-1/2 max-h-[496px] -translate-x-1/2 -translate-y-1/2 border'}"
		style={isFull ? '' : `width: ${width}px`}
		role="dialog"
		aria-modal="true"
		aria-label={label}
	>
		{@render children()}
	</div>
</div>
