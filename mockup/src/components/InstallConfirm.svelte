<script lang="ts">
	import { formatSize } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import { jobReadings } from '../lib/fileops';
	import ModalProgress from './ModalProgress.svelte';
	import Panel from './Panel.svelte';
	import { fit } from '../lib/fit';

	interface InstallConfirmProps {
		overlay: Extract<Overlay, { kind: 'install' }>;
	}

	let { overlay }: InstallConfirmProps = $props();

	const info = $derived(overlay.info);
	const free = $derived(app.model.device('ux0')?.free ?? 0);
	const isTooBig = $derived(info.installedBytes > free);
	const rows = $derived<[string, string][]>([
		['Title ID', info.titleId],
		['Version', info.version],
		['Package', formatSize(info.packageBytes)],
		['Installed', `About ${formatSize(info.installedBytes)}`],
		['Free on ux0', formatSize(free)],
		['Installs to', info.destination]
	]);
	const job = $derived(app.job);
	const share = $derived(job && job.totalBytes > 0 ? job.doneBytes / job.totalBytes : 0);
</script>

<Panel label="Install" width={520} isDismissable={overlay.stage.state !== 'running'}>
	{#if overlay.stage.state === 'confirm'}
		<div class="flex flex-col gap-4 px-6 py-4">
			<div class="flex flex-col gap-0.5">
				<h2 class="truncate text-heading font-bold tracking-[-0.02em]">Install {info.title}</h2>
				<p class="truncate text-small text-muted" use:fit>{app.model.tree.path(overlay.target)}</p>
			</div>
			<dl class="grid grid-cols-[120px_1fr] gap-x-4 gap-y-1.5 text-meta">
				{#each rows as [label, value] (label)}
					<dt class="text-muted">{label}</dt>
					<dd class="truncate" use:fit>{value}</dd>
				{/each}
			</dl>
			{#if info.replaces}
				<p class="text-meta">{info.replaces}</p>
			{/if}
			{#if isTooBig}
				<p class="text-meta font-bold">ux0 doesn't have room for it.</p>
			{/if}
		</div>
		<p class="border-t border-line px-6 py-3 text-meta text-muted">
			{#if !isTooBig}
				<button class="mr-4 hover:text-fg" onclick={() => app.runInstall(overlay)}>
					<span class="font-bold text-fg">×</span> Install
				</button>
			{/if}
			<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
				<span class="font-bold text-fg">○</span> Cancel
			</button>
		</p>
	{:else if overlay.stage.state === 'running'}
		<div class="flex flex-col gap-4 px-6 py-4">
			<h2 class="truncate text-heading font-bold tracking-[-0.02em]">Installing {info.title}</h2>
			<ModalProgress {share} line={app.jobFile()} readings={job ? jobReadings(job) : []} />
		</div>
		<p class="border-t border-line px-6 py-3 text-meta text-muted">
			<button class="hover:text-fg" onclick={() => app.cancelJob()}>
				<span class="font-bold text-fg">○</span> Stop
			</button>
		</p>
	{:else}
		<div class="flex flex-col gap-1 px-6 py-4">
			<h2 class="truncate text-heading font-bold tracking-[-0.02em]">
				{info.title} didn't install
			</h2>
			<p class="text-meta text-muted">{overlay.stage.reason}</p>
		</div>
		<p class="border-t border-line px-6 py-3 text-meta text-muted">
			<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
				<span class="font-bold text-fg">×</span> Done
			</button>
		</p>
	{/if}
</Panel>
