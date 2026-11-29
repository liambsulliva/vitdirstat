<script lang="ts">
	import { formatSize } from '../core';
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	const device = $derived(app.model.device(app.usbDevice));
</script>

<Panel label="USB connected" isFull isDismissable={false}>
	<div class="flex flex-1 flex-col justify-center gap-4 px-12">
		<p class="text-display leading-none font-bold tracking-[-0.03em]">USB connected</p>
		<p class="max-w-[640px] text-heading leading-snug">
			Don't use the Vita. The computer has {app.usbDevice} now.
		</p>
		{#if device}
			<p class="text-meta text-muted">
				{device.device} · {formatSize(device.total)} · {formatSize(device.free)} free
			</p>
		{/if}
		{#if app.sim.isTailnetClosedByUsb}
			<p class="text-meta text-muted">Tailnet is offline while USB is connected.</p>
		{/if}
		<button
			class="mt-4 flex h-[56px] w-[320px] items-center border-2 border-fg px-5 text-left text-body font-bold"
			onclick={() => app.stopUsb()}
		>
			<span class="mr-3">×</span> Disconnect
		</button>
		<p class="text-meta text-muted">Eject the drive on the computer first.</p>
	</div>
</Panel>
