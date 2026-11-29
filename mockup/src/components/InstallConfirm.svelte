<script lang="ts">
	import { formatSize } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface InstallConfirmProps {
		overlay: Extract<Overlay, { kind: 'install' }>;
	}

	let { overlay }: InstallConfirmProps = $props();

	const info = $derived(overlay.info);
	const free = $derived(app.model.device('ux0')?.free ?? 0);
	const isTooBig = $derived(info.installedBytes > free);
	const rows = $derived<[string, string][]>([
		['Title', info.title],
		['Title ID', info.titleId],
		['Version', info.version],
		['Package', formatSize(info.packageBytes)],
		['Installed', `About ${formatSize(info.installedBytes)}`],
		['Free on ux0', formatSize(free)],
		['Installs to', info.destination]
	]);
</script>

<Panel label="Install" width={640}>
	<div class="flex flex-col gap-1 border-b border-line px-6 py-4">
		<h2 class="truncate text-heading font-bold tracking-[-0.02em]">Install {info.title}</h2>
		<p class="truncate text-small text-muted">{app.model.tree.path(overlay.target)}</p>
	</div>
	<dl class="grid grid-cols-[136px_1fr] gap-x-4 gap-y-2 px-6 py-4 text-meta">
		{#each rows as [label, value] (label)}
			<dt class="text-muted">{label}</dt>
			<dd class="break-words">{value}</dd>
		{/each}
	</dl>
	{#if info.replaces}
		<p class="px-6 pb-4 text-meta">{info.replaces} Saves and data folders stay.</p>
	{/if}
	{#if isTooBig}
		<p class="px-6 pb-4 text-meta">
			<span class="font-bold">Not enough room.</span> It needs about {formatSize(
				info.installedBytes
			)} on ux0.
		</p>
	{/if}
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		{#if !isTooBig}<span class="mr-4"><span class="font-bold text-fg">×</span> Install</span>{/if}
		<span class="font-bold text-fg">○</span> Cancel
	</p>
</Panel>
