<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	const usb = $derived(app.usb);
</script>

<Panel label="USB mode" width={520}>
	{#if usb}
		<div class="flex flex-col gap-3 px-6 py-5">
			<h2 class="text-heading font-bold tracking-[-0.02em]">USB mode started</h2>
			<ul class="flex flex-col gap-1 text-meta tabular-nums">
				{#each usb.steps as step, i (i)}
					<li class="flex flex-col">
						<span class="flex gap-2 {step.state === 'running' ? 'text-muted' : ''}">
							<span class="w-[16px] shrink-0 font-bold" aria-hidden="true">
								{step.state === 'done' ? '✓' : step.state === 'failed' ? '✕' : '…'}
							</span>
							<span class={step.state === 'failed' ? 'font-bold' : ''}>
								{step.text}{step.state === 'failed' ? ' failed' : ''}
							</span>
						</span>
						{#if step.reason}
							<span class="pl-[24px] text-muted">{step.reason}</span>
						{/if}
					</li>
				{/each}
			</ul>
			{#if usb.state === 'connected'}
				<p class="text-heading font-bold tracking-[-0.02em]">USB connected!</p>
			{:else if usb.state === 'failed'}
				<p class="text-body font-bold">USB mode didn't start. {usb.device} is still mounted.</p>
			{/if}
		</div>
	{/if}
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.dismissUsb()}>
			<span class="font-bold text-fg">×</span> Done
		</button>
	</p>
</Panel>
