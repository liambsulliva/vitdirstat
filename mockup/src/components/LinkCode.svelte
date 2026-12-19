<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';
	import QrCode from './QrCode.svelte';

	interface LinkCodeProps {
		overlay: Extract<Overlay, { kind: 'link' }>;
	}

	let { overlay }: LinkCodeProps = $props();
</script>

<Panel label={overlay.title} width={520}>
	<div class="flex flex-col gap-4 px-6 py-4">
		<h2 class="text-heading font-bold tracking-[-0.02em]">{overlay.title}</h2>
		<QrCode text={overlay.url} />
		<p class="text-meta break-all">{overlay.url.replace('https://', '')}</p>
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
			<span class="font-bold text-fg">×</span> Done
		</button>
	</p>
</Panel>
