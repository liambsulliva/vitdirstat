<script lang="ts">
	import { app } from '../lib/app.svelte';
	import type { SimOutcome, TailnetState } from '../lib/fileops';
	import { FIRST_VERSION, NEXT_VERSION, type SetupFailure } from '../lib/tailnet';

	const TAILNET: [TailnetState, string][] = [
		['none', 'not installed'],
		['stopped', 'installed, not running'],
		['signedout', 'signed out'],
		['offline', 'running, offline'],
		['running', 'running']
	];
	const SETUPS: [SetupFailure, string][] = [
		['none', 'works'],
		['download', 'download fails'],
		['hash', 'download is damaged'],
		['install', 'install fails'],
		['start', "doesn't start"]
	];
	const isSigningIn = $derived.by(() => {
		const o = app.overlays.at(-1);
		return o?.kind === 'tailnet' && o.stage.state === 'signin';
	});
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
				onclick={() => app.setTailnetState(next(TAILNET, app.sim.tailnet))}
			>
				Tailvita MCP <span class="text-fg">{label(TAILNET, app.sim.tailnet)}</span>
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
			<button
				class="hover:text-fg"
				onclick={() => (app.sim.setupFailure = next(SETUPS, app.sim.setupFailure))}
			>
				Tailnet setup <span class="text-fg">{label(SETUPS, app.sim.setupFailure)}</span>
			</button>
		</li>
		<li>
			<button
				class="hover:text-fg"
				onclick={() => (app.sim.isCompanionRunning = !app.sim.isCompanionRunning)}
			>
				VitaCompanion
				<span class="text-fg">{app.sim.isCompanionRunning ? 'running' : 'not installed'}</span>
			</button>
		</li>
		<li>
			<button
				class="hover:text-fg"
				onclick={() => (app.sim.hasCompanionFiles = !app.sim.hasCompanionFiles)}
			>
				VitaCompanion files
				<span class="text-fg">{app.sim.hasCompanionFiles ? 'in ur0:tai' : 'missing'}</span>
			</button>
		</li>
		<li>
			<button
				class="hover:text-fg"
				onclick={() => (app.sim.hasCompanionBooted = !app.sim.hasCompanionBooted)}
			>
				After a restart, VitaCompanion
				<span class="text-fg">{app.sim.hasCompanionBooted ? 'runs' : "doesn't run"}</span>
			</button>
		</li>
		<li>
			<button
				class="hover:text-fg"
				onclick={() => (app.sim.isFirmwareSupported = !app.sim.isFirmwareSupported)}
			>
				Firmware <span class="text-fg">{app.sim.isFirmwareSupported ? '3.65' : '3.74'}</span>
			</button>
		</li>
		<li>
			<button
				class="hover:text-fg"
				onclick={() =>
					(app.latestVersion = app.latestVersion === FIRST_VERSION ? NEXT_VERSION : FIRST_VERSION)}
			>
				Newest Tailvita MCP <span class="text-fg">{app.latestVersion}</span>
			</button>
		</li>
		<li>
			<button
				class="hover:text-fg"
				onclick={() => (app.sim.isDaemonTooNew = !app.sim.isDaemonTooNew)}
			>
				Installed Tailvita MCP
				<span class="text-fg">{app.sim.isDaemonTooNew ? 'too new' : 'compatible'}</span>
			</button>
		</li>
		{#if isSigningIn}
			<li>
				<button class="text-fg underline hover:no-underline" onclick={() => app.finishSignIn()}>
					Approve the sign-in
				</button>
			</li>
		{/if}
		{#if app.isCompanionSetupPending}
			<li>
				<button class="text-fg underline hover:no-underline" onclick={() => app.reopenApp()}>
					Close and reopen VitDirStat
				</button>
			</li>
		{/if}
		<li>
			<button class="text-fg underline hover:no-underline" onclick={() => app.launchWithUpdate()}>
				Launch with an update
			</button>
		</li>
		<li>
			<button class="text-fg underline hover:no-underline" onclick={() => app.openRecovery()}>
				Launch with an unfinished move
			</button>
		</li>
	</ul>
</div>
