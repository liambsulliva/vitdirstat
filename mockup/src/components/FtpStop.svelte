<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';
	import { fit } from '../lib/fit';

	const clients = $derived(app.ftp?.clients.length ?? 0);
	const active = $derived(app.ftp?.transfers.filter((t) => t.done < t.bytes).length ?? 0);
	const note = $derived.by(() => {
		if (clients === 0) return '';
		const who = clients === 1 ? '1 client disconnects' : `${clients} clients disconnect`;
		if (active === 0) return `${who}.`;
		return `${who} and ${active === 1 ? '1 transfer stops' : `${active} transfers stop`}.`;
	});
</script>

<Panel label="Stop the FTP server?">
	<div class="flex flex-col gap-2 px-6 py-4">
		<h2 class="text-heading font-bold tracking-[-0.02em]">Stop the FTP server?</h2>
		{#if note}<p class="truncate text-meta" use:fit>{note}</p>{/if}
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
