<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	const choices = $derived(app.usbDevices());
	const lines = $derived.by(() => {
		const out = [
			{
				lead: 'The card is unmounted.',
				text: `The computer reads and writes ${app.usbDevice} directly, and VitDirStat can't see it until you disconnect.`
			},
			{
				lead: 'Scans stop.',
				text:
					app.scanProgress !== null
						? 'The scan in progress ends here. Rescan afterwards.'
						: 'Rescan afterwards to see what the computer changed.'
			},
			{
				lead: 'Other apps close.',
				text: 'The system closes anything running in the background first.'
			},
			{
				lead: 'The Vita locks.',
				text: 'A full-screen "USB connected" screen stays up until you press Disconnect.'
			}
		];
		if (app.sim.tailnet === 'running')
			out.push({
				lead: 'Tailnet goes offline.',
				text: "USB mode closes the Tailnet Daemon, and the two can't run at the same time. Open its bubble again afterwards."
			});
		return out;
	});
</script>

<Panel label="Start USB mode" width={640}>
	<div class="flex flex-col gap-1 border-b border-line px-6 py-4">
		<h2 class="text-heading font-bold tracking-[-0.02em]">Start USB mode</h2>
		<p class="text-meta text-muted">
			The computer gets the device below as a USB drive, read and write.
		</p>
	</div>
	<div class="flex h-[48px] items-center gap-4 border-b border-line bg-hover px-6 text-body">
		<span class="w-[72px]">Device</span>
		{#each choices as device (device)}
			<button
				class="h-[28px] border-b-2 text-meta {app.usbDevice === device
					? 'border-fg font-bold'
					: 'border-transparent text-muted hover:text-fg'}"
				onclick={() => (app.usbDevice = device)}
			>
				{device}
			</button>
		{/each}
	</div>
	<div class="flex flex-col gap-2 px-6 py-4">
		{#each lines as line (line.lead)}
			<p class="text-meta leading-snug">
				<span class="font-bold">{line.lead}</span>
				{line.text}
			</p>
		{/each}
		<p class="text-meta leading-snug text-muted">
			Eject the drive on the computer before you disconnect.
		</p>
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">◁ ▷</span> Device
		<span class="ml-4 font-bold text-fg">×</span> Start
		<span class="ml-4 font-bold text-fg">○</span> Cancel
	</p>
</Panel>
