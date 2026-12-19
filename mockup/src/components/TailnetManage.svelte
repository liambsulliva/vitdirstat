<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface TailnetManageProps {
		overlay: Extract<Overlay, { kind: 'tailnetmanage' }>;
	}

	let { overlay }: TailnetManageProps = $props();
	const rows = $derived(app.tailnetActions());
</script>

<Panel label="Tailnet Daemon" width={520}>
	<div class="flex flex-col gap-0.5 px-6 py-4">
		<h2 class="text-heading font-bold tracking-[-0.02em]">Tailnet Daemon {app.daemonVersion}</h2>
		{#if app.sim.tailnet === 'running'}
			<p class="text-meta text-muted">vita.tailnet-name.ts.net</p>
		{/if}
	</div>
	<ul class="border-t border-line">
		{#each rows as row, i (row.id)}
			<li>
				<button
					class="flex h-[44px] w-full items-center px-6 text-left text-body {overlay.index === i
						? 'bg-hover'
						: 'hover:bg-hover/50'}"
					onclick={() => {
						overlay.index = i;
						app.runTailnetAction(row.id);
					}}
				>
					{row.label}
				</button>
			</li>
		{/each}
	</ul>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">×</span> Select
		<button class="ml-4 hover:text-fg" onclick={() => app.closeOverlay()}>
			<span class="font-bold text-fg">○</span> Close
		</button>
	</p>
</Panel>
