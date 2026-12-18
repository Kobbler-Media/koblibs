export type Crumb = { name: string; path: string };

/** The folders from the root down to `path`, each with the path that opens it. */
export function pathCrumbs(path: string): Crumb[] {
	const parts = path.split('/').filter(Boolean);
	const crumbs: Crumb[] = [{ name: '/', path: '/' }];
	let at = '';
	for (const p of parts) {
		at += `/${p}`;
		crumbs.push({ name: p, path: at });
	}
	return crumbs;
}

/** The last folder name in a path, for naming things after the folder picked. */
export function folderName(path: string): string {
	return path.split('/').filter(Boolean).pop() ?? '';
}
