interface SplitConfigPath {
	name: string
	folder: string
	shortFolder: string
}

export function splitConfigPath(path: string): SplitConfigPath {
	const parts = path.split('/')
	const name = parts.pop() ?? path
	const shortFolder =
		parts.length > 2 ? `${parts[0]}/…/${parts[parts.length - 1]}` : parts.join('/')
	return { name, folder: parts.join('/'), shortFolder }
}
