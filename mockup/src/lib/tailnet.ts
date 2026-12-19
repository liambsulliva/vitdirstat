export const DAEMON_VERSION = '1.1.0';
export const OLD_DAEMON_VERSION = '1.0.0';
export const DAEMON_BYTES = 2_163_708;
export const COMPANION_URL = 'https://github.com/liambsulliva/tailvita-mcp';

export type TailnetGoal = 'ftp' | 'settings' | 'companion';
export type TailnetAction = 'update' | 'signin' | 'signout' | 'remove';
export type AskAction = 'companion' | 'update' | 'signout' | 'remove';
export type SetupFailure = 'none' | 'download' | 'hash' | 'install' | 'start';

export type SetupStage =
	| { state: 'confirm' }
	| { state: 'downloading'; done: number }
	| { state: 'installing' }
	| { state: 'starting' }
	| { state: 'signin' }
	| { state: 'failed'; title: string; reason: string };

export const SETUP_FAILED: Record<
	Exclude<SetupFailure, 'none'>,
	{ title: string; reason: string }
> = {
	download: { title: "Tailnet Daemon didn't download", reason: "GitHub didn't answer." },
	hash: { title: "Tailnet Daemon didn't download", reason: 'The file arrived damaged.' },
	install: {
		title: "Tailnet Daemon didn't install",
		reason: 'The promoter refused it with error 0x80870004.'
	},
	start: { title: "Tailnet Daemon didn't start", reason: 'Restart the Vita, then try again.' }
};
