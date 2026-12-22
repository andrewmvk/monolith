/**
 * Writes the `latest.json` that installed apps read to find an update, from the
 * signature files of a release.
 *
 * Usage: node build-monolith-update-manifest.mjs <signatures dir> <owner/repo> <tag>
 */
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const TARGETS = [
	{ suffix: '_x64-setup.exe', platforms: ['windows-x86_64-nsis'] },
	{ suffix: '.app.tar.gz', platforms: ['darwin-x86_64-app', 'darwin-aarch64-app'] },
	{ suffix: '_amd64.AppImage', platforms: ['linux-x86_64-appimage'] },
	{ suffix: '_amd64.deb', platforms: ['linux-x86_64-deb'] },
	{ suffix: '.x86_64.rpm', platforms: ['linux-x86_64-rpm'] },
]

const [directory, repository, tag] = process.argv.slice(2)
if (!directory || !repository || !tag) {
	throw new Error('Expected a signatures directory, a repository and a tag')
}

const signatures = readdirSync(directory).filter((name) => name.endsWith('.sig'))
const platforms = {}
for (const target of TARGETS) {
	const signature = signatures.find((name) => name.endsWith(`${target.suffix}.sig`))
	if (!signature) throw new Error(`No signature for a file ending in ${target.suffix}`)
	const file = signature.slice(0, -'.sig'.length)
	const entry = {
		signature: readFileSync(join(directory, signature), 'utf8').trim(),
		url: `https://github.com/${repository}/releases/download/${tag}/${encodeURIComponent(file)}`,
	}
	for (const platform of target.platforms) platforms[platform] = entry
}

const manifest = {
	version: tag.replace(/^v/, ''),
	pub_date: new Date().toISOString(),
	platforms,
}
writeFileSync('latest.json', `${JSON.stringify(manifest, null, '\t')}\n`)
