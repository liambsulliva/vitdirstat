<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	const device = $derived(app.usb?.device ?? app.usbDevice);
</script>

<Panel label="Stop USB mode?">
	<div class="flex flex-col gap-2 px-6 py-5">
		<h2 class="text-heading font-bold tracking-[-0.02em]">Stop USB mode?</h2>
		<p class="text-meta leading-snug">
			Eject {device} on the computer first. VitDirStat then mounts it again.
		</p>
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.stopUsb()}>
			<span class="font-bold text-fg">×</span> Stop
		</button>
		<button class="ml-4 hover:text-fg" onclick={() => app.closeOverlay()}>
			<span class="font-bold text-fg">○</span> Keep running
		</button>
	</p>
</Panel>
