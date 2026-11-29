<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	const usb = $derived(app.usb);
	// A fixed heading, and one line under it that each step replaces while it runs.
	const status = $derived.by(() => {
		if (!usb) return null;
		if (usb.state === 'connected') return { heading: 'USB connected!', line: '' };
		const failed = usb.steps.find((s) => s.state === 'failed');
		if (failed) return { heading: "USB mode didn't start", line: failed.reason ?? '' };
		return { heading: 'USB connecting…', line: usb.steps.at(-1)?.text ?? '' };
	});
</script>

<Panel label="USB mode" width={520}>
	{#if status}
		<div class="flex flex-col gap-1 px-6 py-5" aria-live="polite">
			<p class="text-heading font-bold tracking-[-0.02em]">{status.heading}</p>
			{#if status.line}
				<p class="text-meta text-muted">{status.line}</p>
			{/if}
		</div>
	{/if}
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.dismissUsb()}>
			<span class="font-bold text-fg">×</span> Done
		</button>
	</p>
</Panel>
