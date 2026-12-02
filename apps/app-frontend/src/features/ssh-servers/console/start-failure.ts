const FATAL_START_MARKERS = [
	/you need to agree to the eula/i,
	/failed to start the minecraft server/i,
	/address already in use/i,
	/failed to bind to port/i,
	/unsupportedclassversionerror/i,
	/crash report saved/i,
	/exception in thread/i,
]

const MAX_LINE_CHARS = 300

export function findStartFailure(lines: string[]): string | null {
	const found = lines.find((line) => FATAL_START_MARKERS.some((marker) => marker.test(line)))
	return found ? found.trim().slice(0, MAX_LINE_CHARS) : null
}
