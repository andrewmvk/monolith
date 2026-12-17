export function joinDisplayPath(basePath: string | undefined, itemPath: string) {
	if (!basePath) return itemPath

	const separator = basePath.includes('\\') ? '\\' : '/'
	const path = itemPath.replace(/^[\\/]+/, '').replace(/[\\/]+/g, separator)
	const base = basePath.replace(/[\\/]+$/, '')

	return path ? `${base}${separator}${path}` : basePath
}

export function pathSegments(path: string) {
	return path.split('/').filter(Boolean)
}

export function breadcrumbPath(segments: string[], index: number) {
	return index === -1 ? '/' : segments.slice(0, index + 1).join('/')
}

export function childFolderPath(currentPath: string, name: string) {
	return currentPath.endsWith('/') ? `${currentPath}${name}` : `${currentPath}/${name}`
}
