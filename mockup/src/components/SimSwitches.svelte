<script lang="ts">
	import { app } from '../lib/app.svelte';
	import type { SimOutcome, TailnetState } from '../lib/fileops';

	const TAILNET: [TailnetState, string][] = [
		['none', 'not installed'],
		['stopped', 'installed, not running'],
		['offline', 'running, offline'],
		['running', 'running']
	];
	const OUTCOMES: [SimOutcome, string][] = [
		['normal', 'goes through'],
		['conflict', 'hits a name conflict'],
		['failure', 'has one failure']
	];

	function next<T>(list: [T, string][], value: T): T {
		const i = list.findIndex(([v]) => v === value);
		return list[(i + 1) % list.length][0];
	}

	const label = <T,>(list: [T, string][], value: T) => list.find(([v]) => v === value)?.[1];
</script>

<div class="flex flex-col gap-1">
	<p class="text-meta text-fg">
		Mockup switches, for states the Vita reports. Not part of the app.
	</p>
	<ul class="flex flex-wrap gap-x-4 gap-y-1">
		<li>
			<button class="hover:text-fg" onclick={() => (app.sim.isWifiOn = !app.sim.isWifiOn)}>
				Wi-Fi <span class="text-fg">{app.sim.isWifiOn ? 'on' : 'off'}</span>
			</button>
		</li>
		<li>
			<button class="hover:text-fg" onclick={() => (app.sim.isPstv = !app.sim.isPstv)}>
				Unit <span class="text-fg">{app.sim.isPstv ? 'PS TV' : 'Vita'}</span>
			</button>
		</li>
		<li>
			<button
				class="hover:text-fg"
				onclick={() => {
					app.sim.tailnet = next(TAILNET, app.sim.tailnet);
					app.sim.isTailnetClosedByUsb = false;
				}}
			>
				Tailnet Daemon <span class="text-fg">{label(TAILNET, app.sim.tailnet)}</span>
			</button>
		</li>
		<li>
			<button
				class="hover:text-fg"
				onclick={() => (app.sim.outcome = next(OUTCOMES, app.sim.outcome))}
			>
				Next operation <span class="text-fg">{label(OUTCOMES, app.sim.outcome)}</span>
			</button>
		</li>
		<li>
			<button class="text-fg underline hover:no-underline" onclick={() => app.openRecovery()}>
				Launch with an unfinished move
			</button>
		</li>
	</ul>
</div>
