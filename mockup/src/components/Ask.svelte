<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface AskProps {
		overlay: Extract<Overlay, { kind: 'ask' }>;
	}

	let { overlay }: AskProps = $props();
</script>

<Panel label={overlay.title} width={520}>
	<div class="flex flex-col gap-2 px-6 py-4">
		<h2 class="text-heading font-bold tracking-[-0.02em]">{overlay.title}</h2>
		{#if overlay.note}<p class="text-meta">{overlay.note}</p>{/if}
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.runAsk(overlay.action)}>
			<span class="font-bold text-fg">×</span>
			{overlay.verb}
		</button>
		<button class="ml-4 hover:text-fg" onclick={() => app.dismissAsk(overlay.action)}>
			<span class="font-bold text-fg">○</span>
			{overlay.dismiss ?? 'Cancel'}
		</button>
	</p>
</Panel>
