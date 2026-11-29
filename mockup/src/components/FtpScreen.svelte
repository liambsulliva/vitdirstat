<script lang="ts">
	import { formatSize } from '../core';
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface FtpScreenProps {
		via: 'lan' | 'tailnet';
	}

	let { via }: FtpScreenProps = $props();

	const ftp = $derived(app.ftp);
	const title = $derived(via === 'lan' ? 'FTP' : 'FTP over Tailnet');
	const network = $derived(via === 'lan' ? 'this Wi-Fi network' : 'your tailnet');

	function since(at: number): string {
		return new Date(at).toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
	}
</script>

<Panel label={title} isFull isDismissable={false}>
	<div class="flex h-[64px] shrink-0 items-end justify-between border-b border-line px-6 pb-3">
		<h2 class="text-title leading-none font-bold tracking-[-0.03em]">{title}</h2>
		<p class="text-meta text-muted">
			{ftp ? 'Running. The Vita stays awake until you stop it.' : 'Not running'}
		</p>
	</div>
	{#if !ftp}
		<div class="flex flex-1 flex-col gap-3 px-6 pt-8">
			<p class="text-heading font-bold tracking-[-0.02em]">Connect to Wi-Fi first</p>
			<p class="max-w-[640px] text-body leading-snug text-muted">
				Wi-Fi is off, so nothing is running. Turn it on in the system Settings under Network, then
				open FTP again.
			</p>
		</div>
		<p class="shrink-0 border-t border-line px-6 py-3 text-meta text-muted">
			<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
				<span class="font-bold text-fg">○</span> Back
			</button>
		</p>
	{:else}
		<div class="grid min-h-0 flex-1 grid-cols-[1fr_380px]">
			<div class="flex min-w-0 flex-col gap-4 px-6 pt-5">
				<div class="flex flex-col gap-0.5">
					<p class="text-small text-muted">Address</p>
					<p class="text-heading font-bold tracking-[-0.02em] break-all">{ftp.address}</p>
				</div>
				<div class="flex flex-col gap-0.5">
					<p class="text-small text-muted">User name</p>
					<p class="text-body">Anything</p>
				</div>
				{#if ftp.pin}
					<div class="flex flex-col gap-0.5">
						<p class="text-small text-muted">PIN, as the password</p>
						<p class="text-display leading-none font-bold tracking-[0.08em] tabular-nums">
							{ftp.pin.slice(0, 3)}&nbsp;{ftp.pin.slice(3)}
						</p>
						<p class="text-small text-muted">A new PIN each time FTP starts.</p>
					</div>
				{:else}
					<div class="flex flex-col gap-1 border-2 border-fg px-4 py-3">
						<p class="text-body font-bold">Open mode, no PIN</p>
						<p class="text-meta leading-snug">
							Anyone on {network} can read and change everything on the card. Turn on the PIN in Settings
							under FTP sign-in.
						</p>
					</div>
				{/if}
				{#if via === 'tailnet'}
					<p class="text-meta text-muted">
						Only devices on your tailnet can reach this address, from anywhere.
					</p>
				{/if}
			</div>
			<div class="flex min-h-0 flex-col border-l border-line">
				<h3 class="px-6 pt-5 pb-1 text-meta font-bold">
					Connected <span class="font-normal text-muted">{ftp.clients.length}</span>
				</h3>
				<ul>
					{#each ftp.clients as client (client.address)}
						<li class="flex items-baseline justify-between gap-3 border-b border-line px-6 py-2">
							<span class="flex min-w-0 flex-col">
								<span class="truncate text-meta">{client.address}</span>
								<span class="text-small text-muted">{client.software}</span>
							</span>
							<span class="shrink-0 text-small text-muted">since {since(client.at)}</span>
						</li>
					{:else}
						<li class="px-6 py-2 text-meta text-muted">Nobody yet.</li>
					{/each}
				</ul>
				<h3 class="px-6 pt-5 pb-1 text-meta font-bold">Transfers</h3>
				<ul class="no-scrollbar min-h-0 overflow-y-auto">
					{#each ftp.transfers as transfer (transfer.id)}
						{@const isDone = transfer.done >= transfer.bytes}
						<li class="flex flex-col gap-1 border-b border-line px-6 py-2">
							<span class="truncate text-meta">{transfer.path}</span>
							<div class="h-[4px] bg-line">
								<div
									class="h-full bg-fg"
									style="width: {(transfer.done / transfer.bytes) * 100}%"
								></div>
							</div>
							<span class="flex justify-between text-small text-muted tabular-nums">
								<span>{transfer.isUpload ? 'To the Vita' : 'From the Vita'}</span>
								<span>
									{isDone
										? `Done, ${formatSize(transfer.bytes)}`
										: `${formatSize(transfer.done)} of ${formatSize(transfer.bytes)}`}
								</span>
							</span>
						</li>
					{:else}
						<li class="px-6 py-2 text-meta text-muted">None yet.</li>
					{/each}
				</ul>
			</div>
		</div>
		<p class="shrink-0 border-t border-line px-6 py-3 text-meta text-muted">
			<button class="hover:text-fg" onclick={() => app.stopFtp()}>
				<span class="font-bold text-fg">○</span> Stop
			</button>
		</p>
	{/if}
</Panel>
