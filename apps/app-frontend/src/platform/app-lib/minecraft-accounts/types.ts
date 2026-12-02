export type MinecraftAccountType = 'microsoft' | 'offline'

export interface MinecraftAccountProfile {
	id: string
	name: string
}

export interface MinecraftCredentials {
	account_type: MinecraftAccountType
	profile: MinecraftAccountProfile
	access_token: string
	refresh_token: string
	expires: string
	active: boolean
}
