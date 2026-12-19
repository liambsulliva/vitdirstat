<script lang="ts">
	import { formatSize } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import { DAEMON_BYTES, DAEMON_VERSION } from '../lib/tailnet';
	import { fit } from '../lib/fit';
	import { qrPanelSide } from '../lib/qr';
	import ModalProgress from './ModalProgress.svelte';
	import Panel from './Panel.svelte';
	import QrCode from './QrCode.svelte';

	interface TailnetSetupProps {
		overlay: Extract<Overlay, { kind: 'tailnet' }>;
	}

	let { overlay }: TailnetSetupProps = $props();

	const stage = $derived(overlay.stage);
	const isUpdate = $derived(app.daemonVersion !== null);
	const verb = $derived(isUpdate ? 'Update' : 'Install');
	const width = $derived(stage.state === 'signin' ? qrPanelSide(app.signInUrl) : 520);
	const size = formatSize(DAEMON_BYTES);
</script>

<Panel
	label="Tailnet"
	{width}
	isSquare={stage.state === 'signin'}
	isDismissable={stage.state !== 'installing'}
>
	<div class="flex flex-1 flex-col justify-center gap-4 px-6 py-4" aria-live="polite">
		{#if stage.state === 'confirm'}
			<h2 class="text-heading font-bold tracking-[-0.02em]">{verb} Tailnet Daemon?</h2>
			<dl class="grid grid-cols-[120px_1fr] gap-x-4 gap-y-1.5 text-meta">
				<dt class="text-muted">Version</dt>
				<dd>{DAEMON_VERSION}, experimental</dd>
				<dt class="text-muted">Download</dt>
				<dd>{size}</dd>
			</dl>
		{:else if stage.state === 'downloading'}
			<h2 class="text-heading font-bold tracking-[-0.02em]">Downloading Tailnet Daemon</h2>
			<ModalProgress
				share={stage.done / DAEMON_BYTES}
				line="Version {DAEMON_VERSION}"
				amount="{formatSize(stage.done)} of {size}"
			/>
		{:else if stage.state === 'installing'}
			<h2 class="text-heading font-bold tracking-[-0.02em]">Installing Tailnet Daemon…</h2>
		{:else if stage.state === 'starting'}
			<h2 class="text-heading font-bold tracking-[-0.02em]">Connecting to Tailscale…</h2>
		{:else if stage.state === 'signin'}
			<div class="flex flex-col items-center gap-4 text-center">
				<h2 class="text-heading font-bold tracking-[-0.02em]">Sign in to Tailscale</h2>
				<QrCode text={app.signInUrl} />
				<p class="max-w-full truncate text-meta" use:fit>{app.signInUrl.replace('https://', '')}</p>
			</div>
		{:else}
			<div class="flex flex-col gap-1">
				<h2 class="text-heading font-bold tracking-[-0.02em]">{stage.title}</h2>
				<p class="text-meta text-muted">{stage.reason}</p>
			</div>
		{/if}
	</div>
	{#if stage.state !== 'installing'}
		<p
			class="border-t border-line px-6 py-3 text-meta text-muted {stage.state === 'signin'
				? 'text-center'
				: ''}"
		>
			{#if stage.state === 'confirm'}
				<button class="mr-4 hover:text-fg" onclick={() => app.installDaemon()}>
					<span class="font-bold text-fg">×</span>
					{verb}
				</button>
			{:else if stage.state === 'failed'}
				<button class="mr-4 hover:text-fg" onclick={() => app.retryTailnet()}>
					<span class="font-bold text-fg">×</span> Try again
				</button>
			{/if}
			<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
				<span class="font-bold text-fg">○</span> Cancel
			</button>
		</p>
	{/if}
</Panel>
