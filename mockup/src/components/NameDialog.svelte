<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface NameDialogProps {
		overlay: Extract<Overlay, { kind: 'name' }>;
	}

	let { overlay }: NameDialogProps = $props();
	let input: HTMLInputElement | undefined = $state();
	let before = '';

	const KEYS = ['1234567890', 'qwertyuiop', 'asdfghjkl-', "zxcvbnm_.'"];

	const tree = $derived(app.model.tree);
	const isRename = $derived(overlay.mode === 'rename');
	const title = $derived(isRename ? `Rename ${tree.name[overlay.target]}` : 'New folder');
	const where = $derived(isRename ? tree.path(overlay.target) : `In ${tree.path(overlay.target)}`);
	const problem = $derived(app.nameProblem(overlay));
	const isUntouched = $derived(isRename && overlay.value === tree.name[overlay.target]);
	const caution = $derived.by(() => {
		if (!isRename || !app.isExpertMode) return null;
		const note = app.sourceNote(overlay.target);
		return note.level === 'never' || note.level === 'managed' ? note.text : null;
	});

	$effect(() => {
		if (overlay.isKeyboardOpen) {
			before = overlay.value;
			input?.focus();
			input?.select();
		}
	});

	function closeKeyboard(isDone: boolean) {
		if (!isDone) overlay.value = before;
		overlay.isKeyboardOpen = false;
		if (isDone) overlay.index = 1;
	}

	function type(key: string) {
		overlay.value += key;
		input?.focus();
	}
</script>

<Panel label={title} width={560}>
	<div class="flex flex-col gap-1 border-b border-line px-6 py-4">
		<h2 class="truncate text-heading font-bold tracking-[-0.02em]">{title}</h2>
		<p class="truncate text-small text-muted">{where}</p>
	</div>
	<div class="flex flex-col gap-3 px-6 py-4">
		<button
			class="flex h-[48px] w-full items-center justify-between border px-3 text-left {overlay.index ===
			0
				? 'border-2 border-fg'
				: 'border-line'}"
			onclick={() => {
				overlay.index = 0;
				overlay.isKeyboardOpen = true;
			}}
		>
			<span class="truncate text-body">{overlay.value}</span>
			<span class="shrink-0 pl-4 text-meta text-muted">
				<span class="font-bold text-fg">×</span> Edit
			</span>
		</button>
		{#if problem && !isUntouched}
			<p class="text-meta"><span class="font-bold">Can't use this name.</span> {problem}</p>
		{:else}
			<p class="text-meta text-muted">× opens the system keyboard.</p>
		{/if}
		{#if caution}
			<p class="text-small"><span class="font-bold">Expert mode.</span> {caution}</p>
		{/if}
		<button
			class="flex h-[48px] w-full items-center border-2 px-5 text-left text-body font-bold {overlay.index ===
			1
				? 'border-fg'
				: 'border-line'} {problem ? 'text-muted' : ''}"
			aria-disabled={!!problem}
			onpointerenter={() => (overlay.index = 1)}
			onclick={() => app.finishName(overlay)}
		>
			{isRename ? 'Rename' : 'Make folder'}
		</button>
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">↑ ↓</span> Choose
		<span class="ml-4 font-bold text-fg">×</span> OK
		<span class="ml-4 font-bold text-fg">○</span> Cancel
	</p>
</Panel>

{#if overlay.isKeyboardOpen}
	<div
		class="absolute inset-0 z-50 flex flex-col bg-card"
		role="dialog"
		aria-label="System keyboard"
	>
		<div
			class="flex items-center justify-between border-b border-line px-6 py-2 text-small text-muted"
		>
			<span>{title}</span>
			<span>System keyboard. The Vita draws this screen, not VitDirStat.</span>
		</div>
		<div class="flex items-center gap-3 px-6 py-4">
			<input
				bind:this={input}
				class="h-[48px] min-w-0 flex-1 border-2 border-fg bg-bg px-3 text-body outline-none"
				value={overlay.value}
				aria-label="Name"
				oninput={(e) => (overlay.value = e.currentTarget.value)}
				onkeydown={(e) => {
					if (e.key === 'Enter') closeKeyboard(true);
					if (e.key === 'Escape') closeKeyboard(false);
				}}
			/>
		</div>
		<div class="mt-auto flex flex-col gap-1 px-6 pb-4">
			{#each KEYS as row (row)}
				<div class="flex gap-1">
					{#each row.split('') as key (key)}
						<button
							class="h-[44px] flex-1 border border-line bg-bg text-body hover:bg-hover"
							onclick={() => type(key)}
						>
							{key}
						</button>
					{/each}
				</div>
			{/each}
			<div class="flex gap-1">
				<button
					class="h-[44px] w-[120px] border border-line bg-bg text-meta hover:bg-hover"
					onclick={() => closeKeyboard(false)}
				>
					Cancel
				</button>
				<button
					class="h-[44px] flex-1 border border-line bg-bg text-meta hover:bg-hover"
					onclick={() => type(' ')}
				>
					Space
				</button>
				<button
					class="h-[44px] w-[120px] border border-line bg-bg text-meta hover:bg-hover"
					onclick={() => {
						overlay.value = overlay.value.slice(0, -1);
						input?.focus();
					}}
				>
					Delete
				</button>
				<button
					class="h-[44px] w-[120px] border-2 border-fg bg-bg text-meta font-bold hover:bg-hover"
					onclick={() => closeKeyboard(true)}
				>
					Done
				</button>
			</div>
		</div>
	</div>
{/if}
