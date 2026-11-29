<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	const clients = $derived(app.ftp?.clients.length ?? 0);
	const active = $derived(app.ftp?.transfers.filter((t) => t.done < t.bytes).length ?? 0);
	const note = $derived.by(() => {
		if (clients === 0) return 'Nobody is connected.';
		const who = clients === 1 ? 'The connected client is' : `The ${clients} connected clients are`;
		const what =
			active === 0
				? ''
				: active === 1
					? ' The transfer in progress stops, and its partial file is removed.'
					: ` The ${active} transfers in progress stop, and their partial files are removed.`;
		return `${who} disconnected.${what}`;
	});
</script>

<Panel label="Stop the FTP server?">
	<div class="flex flex-col gap-2 px-6 py-5">
		<h2 class="text-heading font-bold tracking-[-0.02em]">Stop the FTP server?</h2>
		<p class="text-meta leading-snug">{note}</p>
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.stopFtp()}>
			<span class="font-bold text-fg">×</span> Stop
		</button>
		<button class="ml-4 hover:text-fg" onclick={() => app.closeOverlay()}>
			<span class="font-bold text-fg">○</span> Keep running
		</button>
	</p>
</Panel>
