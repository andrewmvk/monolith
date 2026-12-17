/**
 * The properties of a server, in the shape the hosting panel uses: the known ones by their
 * underscore names, and every other key as written.
 */
export interface SshServerProperties {
	known: Record<string, string>
	custom: Record<string, string>
}

/** Changes to apply. A value of `null` removes the property. */
export interface SshPropertiesPatch {
	known?: Record<string, string | null | undefined>
	custom?: Record<string, string | null | undefined>
}
