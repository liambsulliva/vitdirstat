<script lang="ts">
	import type { Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';
	import { fit } from '../lib/fit';

	interface SfoViewerProps {
		overlay: Extract<Overlay, { kind: 'sfo' }>;
	}

	let { overlay }: SfoViewerProps = $props();
	let items: HTMLElement[] = $state([]);

	$effect(() => {
		items[overlay.index]?.scrollIntoView({ block: 'nearest' });
	});
</script>

<Panel label="param.sfo" width={600}>
	<div class="flex flex-col gap-1 border-b border-line px-6 py-4">
		<h2 class="truncate text-heading font-bold tracking-[-0.02em]">{overlay.name}</h2>
		<p class="truncate text-small text-muted" use:fit>{overlay.path}</p>
	</div>
	<ul class="no-scrollbar min-h-0 overflow-y-auto py-1">
		{#each overlay.rows as [key, value], i (key)}
			<li bind:this={items[i]}>
				<button
					class="grid w-full grid-cols-[184px_1fr] gap-4 px-6 py-1.5 text-left text-meta {overlay.index ===
					i
						? 'bg-hover'
						: 'hover:bg-hover/50'}"
					onclick={() => (overlay.index = i)}
				>
					<code class="text-muted">{key}</code>
					<span class="break-all">{value}</span>
				</button>
			</li>
		{/each}
	</ul>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">↑ ↓</span> Scroll
		<span class="ml-4 font-bold text-fg">○</span> Close
	</p>
</Panel>
