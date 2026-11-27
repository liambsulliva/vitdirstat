export const USER_DEVICES = ['ux0', 'uma0', 'imc0', 'xmc0', 'grw0'];

export interface GlobMatch {
	tid?: string;
	dir?: string;
}

/**
 * Compiles a rule glob to a case-insensitive regular expression.
 * `{dev}` is any user storage device, `{TID}` captures a title ID, `{DIR}` captures one folder name (never a file),
 * `{a,b}` is an alternation, `**` crosses folders, and a trailing `/**` also matches the folder itself.
 */
export function compileGlob(glob: string): RegExp {
	let src = '';
	let i = 0;
	while (i < glob.length) {
		const ch = glob[i];
		if (glob.startsWith('/**', i) && i + 3 === glob.length) {
			src += '(?:/.*)?';
			i += 3;
		} else if (glob.startsWith('**', i)) {
			src += '.*';
			i += 2;
			if (glob[i] === '/') {
				src = src.slice(0, -2) + '(?:.*/)?';
				i++;
			}
		} else if (ch === '*') {
			src += '[^/]*';
			i++;
		} else if (ch === '?') {
			src += '[^/]';
			i++;
		} else if (ch === '{') {
			const end = glob.indexOf('}', i);
			const token = glob.slice(i + 1, end);
			if (token === 'dev') src += `(?:${USER_DEVICES.join('|')})`;
			else if (token === 'TID') src += '(?<tid>[A-Z0-9]{9})';
			else if (token === 'DIR') src += '(?<dir>[^/]+)';
			else src += `(?:${token.split(',').map(escape).join('|')})`;
			i = end + 1;
		} else {
			src += escape(ch);
			i++;
		}
	}
	return new RegExp(`^${src}$`, 'i');
}

function escape(s: string): string {
	return s.replace(/[.+^$()|[\]\\]/g, '\\$&');
}

export function matchGlob(re: RegExp, path: string): GlobMatch | null {
	const m = re.exec(path);
	if (!m) return null;
	return { tid: m.groups?.tid?.toUpperCase(), dir: m.groups?.dir };
}
