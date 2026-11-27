<script lang="ts">
	import type { NodeId } from '../core';
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface NoticeProps {
		target?: NodeId;
		title?: string;
		lines?: string[];
	}

	let { target, title, lines = [] }: NoticeProps = $props();
	const note = $derived(target !== undefined ? app.note(target) : null);
</script>

<Panel label={title ?? 'Locked'} width={520}>
	<div class="flex flex-col gap-3 px-6 py-5">
		{#if note && target !== undefined}
			<h2 class="text-heading font-bold tracking-[-0.02em]">{app.tree().name[target]} is locked</h2>
			<p class="text-body leading-snug">
				<span class="font-bold">{note.lead}</span>
				{#if note.holds}It holds <span class="break-all">{note.holds}</span>, which is{/if}
				{note.category}{#if note.rule}&nbsp;(rule <code class="bg-card px-1">
						{note.rule}
					</code>){/if}.
				{note.text}
			</p>
		{:else}
			<h2 class="text-heading font-bold tracking-[-0.02em]">{title}</h2>
			{#each lines as line, i (i)}
				<p class="text-meta leading-snug {i === 0 ? 'text-body' : 'text-muted'}">{line}</p>
			{/each}
		{/if}
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">○</span> Close
	</p>
</Panel>
