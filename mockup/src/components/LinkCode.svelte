<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import { fit } from '../lib/fit';
	import { qrPanelSide } from '../lib/qr';
	import Panel from './Panel.svelte';
	import QrCode from './QrCode.svelte';

	interface LinkCodeProps {
		overlay: Extract<Overlay, { kind: 'link' }>;
	}

	let { overlay }: LinkCodeProps = $props();
</script>

<Panel label={overlay.title} width={qrPanelSide(overlay.url)} isSquare>
	<div class="flex flex-1 flex-col items-center justify-center gap-4 px-6 py-4 text-center">
		<h2 class="text-heading font-bold tracking-[-0.02em]">{overlay.title}</h2>
		<QrCode text={overlay.url} />
		<p class="max-w-full truncate text-meta" use:fit>{overlay.url.replace('http://', '')}</p>
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		{#if overlay.canRestart}
			<button class="mr-4 hover:text-fg" onclick={() => app.askRestart()}>
				<span class="font-bold text-fg">×</span> Restart Vita
			</button>
		{/if}
		<button class="hover:text-fg" onclick={() => app.closeLink()}>
			<span class="font-bold text-fg">○</span>
			{overlay.canRestart ? 'Cancel' : 'Close'}
		</button>
	</p>
</Panel>
