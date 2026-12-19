<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import { fit } from '../lib/fit';
	import { qrPanelWidth } from '../lib/qr';
	import Panel from './Panel.svelte';
	import QrCode from './QrCode.svelte';

	interface LinkCodeProps {
		overlay: Extract<Overlay, { kind: 'link' }>;
	}

	let { overlay }: LinkCodeProps = $props();
</script>

<Panel label={overlay.title} width={qrPanelWidth(overlay.url)}>
	<div class="flex flex-col items-center gap-4 px-6 py-4 text-center">
		<h2 class="text-heading font-bold tracking-[-0.02em]">{overlay.title}</h2>
		<QrCode text={overlay.url} />
		<p class="w-full truncate text-meta" use:fit>{overlay.url.replace('https://', '')}</p>
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
			<span class="font-bold text-fg">×</span> Done
		</button>
	</p>
</Panel>
