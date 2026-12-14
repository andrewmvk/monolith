<template>
	<div class="relative h-screen w-full select-none max-h-[min(70vh,750px)]">
		<div v-if="propsData" class="flex h-full w-full flex-col justify-between gap-4">
			<div class="flex flex-col gap-4">
				<Admonition
					v-if="hasNoProperties && !source.missingPropertiesBelow"
					type="warning"
					:body="missingPropertiesBody"
				/>
				<div class="flex flex-col gap-2">
					<div class="m-0">
						Edit the Minecraft server properties file here, or use the
						<AutoLink
							class="goto-link !inline-block"
							:to="filesTabLink"
							@click="onFilesTabLinkClick"
						>
							Files tab
						</AutoLink>
						to edit the full file. If you're unsure about a setting, the
						<AutoLink
							class="goto-link !inline-block"
							to="https://minecraft.wiki/w/Server.properties"
							target="_blank"
						>
							Minecraft Wiki
						</AutoLink>
						has more details.
					</div>
				</div>

				<div class="w-full text-sm">
					<label for="search-server-properties" class="sr-only"> Search server properties </label>
					<SearchInput
						id="search-server-properties"
						v-model="searchInput"
						wrapper-class="w-full"
						name="search"
						placeholder="Search server properties..."
					/>
				</div>
				<div class="flex flex-col gap-3" :class="source.missingPropertiesBelow ? 'pb-6' : 'pb-2'">
					<div class="flex flex-col gap-6">
						<!-- Basic Properties -->
						<!-- [&:not(:has(*:not(:empty)))]:hidden is to hide parent if all children are empty -->
						<div class="[&:not(:has(*:not(:empty)))]:hidden">
							<div class="flex w-full flex-col gap-4">
								<div v-if="isPropertyVisible('gamemode')" class="flex min-h-10 items-center gap-4">
									<span
										v-tooltip="'Gamemode'"
										class="min-w-0 flex-1 truncate font-semibold text-contrast"
										>Gamemode</span
									>
									<Chips
										v-model="combinedGamemode"
										:items="gamemodeItems"
										:format-label="capitalize"
										:disabled-items="canUseAdvancedSettings ? [] : gamemodeItems"
										:disabled-tooltip="advancedActionTooltip"
									/>
								</div>

								<div
									v-if="combinedGamemode !== 'hardcore' && isPropertyVisible('difficulty')"
									class="flex min-h-10 items-center gap-4"
								>
									<span
										v-tooltip="'Difficulty'"
										class="min-w-0 flex-1 truncate font-semibold text-contrast"
										>Difficulty</span
									>
									<Chips
										v-model="selectedDifficulty"
										:items="difficultyItems"
										:format-label="capitalize"
										:disabled-items="canUseAdvancedSettings ? [] : difficultyItems"
										:disabled-tooltip="advancedActionTooltip"
									/>
								</div>

								<div v-if="isPropertyVisible('max_players')" class="flex h-10 items-center gap-4">
									<span
										v-tooltip="'Max players'"
										class="min-w-0 flex-1 truncate font-semibold text-contrast"
										>Max players</span
									>
									<Input
										id="server-property-max-players"
										v-tooltip="advancedActionTooltip"
										:model-value="liveProperties.max_players"
										type="number"
										placeholder="20"
										wrapper-class="w-[100px] shrink-0"
										input-class="text-right"
										:disabled="!canUseAdvancedSettings"
										@update:model-value="liveProperties.max_players = String($event)"
									/>
								</div>

								<div v-if="isPropertyVisible('motd')" class="flex flex-col gap-1">
									<div class="flex h-10 items-center gap-4">
										<span v-tooltip="'MOTD'" class="min-w-0 truncate font-semibold text-contrast">
											MOTD
										</span>
										<Input
											id="server-property-motd"
											v-model="liveProperties.motd"
											v-tooltip="advancedActionTooltip"
											placeholder="A Minecraft Server"
											wrapper-class="min-w-[200px] flex-1"
											:disabled="!canUseAdvancedSettings"
										/>
									</div>
									<InlineValidationMessage :message="motdValidationMessage" class="text-sm" />
								</div>

								<div v-if="isPropertyVisible('allow_flight')" class="flex h-10 items-center gap-4">
									<span
										v-tooltip="'Allow flight'"
										class="min-w-0 flex-1 truncate font-semibold text-contrast"
										>Allow flight</span
									>
									<Toggle
										id="server-property-allow-flight"
										v-tooltip="advancedActionTooltip"
										class="shrink-0"
										:model-value="liveProperties.allow_flight === 'true'"
										:disabled="!canUseAdvancedSettings"
										@update:model-value="liveProperties.allow_flight = $event ? 'true' : 'false'"
									/>
								</div>

								<div v-if="isPropertyVisible('allow_cheats')" class="flex h-10 items-center gap-4">
									<span
										v-tooltip="'Allow cheats'"
										class="min-w-0 flex-1 truncate font-semibold text-contrast"
										>Allow cheats</span
									>
									<Toggle
										id="server-property-allow-cheats"
										v-tooltip="advancedActionTooltip"
										class="shrink-0"
										:model-value="liveProperties.allow_cheats === 'true'"
										:disabled="!canUseAdvancedSettings"
										@update:model-value="liveProperties.allow_cheats = $event ? 'true' : 'false'"
									/>
								</div>

								<div v-if="isPropertyVisible('white_list')" class="flex h-10 items-center gap-4">
									<span
										v-tooltip="'Enable whitelist'"
										class="min-w-0 flex-1 truncate font-semibold text-contrast"
										>Enable whitelist</span
									>
									<Toggle
										id="server-property-whitelist"
										v-model="whitelistEnabled"
										v-tooltip="advancedActionTooltip"
										class="shrink-0"
										:disabled="!canUseAdvancedSettings"
									/>
								</div>

								<div
									v-if="isPropertyVisible('spawn_protection')"
									class="flex h-10 items-center gap-4"
								>
									<span
										v-tooltip="'Enable spawn protection'"
										class="min-w-0 flex-1 truncate font-semibold text-contrast"
									>
										Enable spawn protection
									</span>
									<Toggle
										id="server-property-spawn-protection-toggle"
										v-model="spawnProtectionEnabled"
										v-tooltip="advancedActionTooltip"
										class="shrink-0"
										:disabled="!canUseAdvancedSettings"
									/>
								</div>

								<div
									v-if="spawnProtectionEnabled && isPropertyVisible('spawn_protection')"
									class="flex h-10 items-center gap-4"
								>
									<span
										v-tooltip="'Protection radius'"
										class="min-w-0 flex-1 truncate font-semibold text-contrast"
										>Protection radius</span
									>
									<Input
										id="server-property-spawn-protection-radius"
										v-tooltip="advancedActionTooltip"
										:model-value="liveProperties.spawn_protection"
										type="number"
										wrapper-class="w-[100px] shrink-0"
										input-class="text-right"
										:disabled="!canUseAdvancedSettings"
										@update:model-value="liveProperties.spawn_protection = String($event)"
									/>
								</div>
							</div>
						</div>
					</div>
					<Admonition
						v-if="hasNoProperties && source.missingPropertiesBelow"
						type="warning"
						:body="missingPropertiesBody"
					/>
					<hr
						v-if="hasVisibleAdvancedProperties"
						class="m-0 h-px w-full border-none bg-surface-4"
						aria-hidden="true"
					/>
					<!-- Advanced Properties -->
					<Accordion
						v-if="hasVisibleAdvancedProperties"
						overflow-visible
						:force-open="isSearchActive"
						button-class="flex w-full flex-col gap-2 bg-transparent m-0 p-0 border-none"
					>
						<template #title>
							<span class="font-display text-lg font-semibold text-contrast"
								>Advanced properties</span
							>
						</template>

						<div class="flex flex-col gap-6 pt-4">
							<template v-for="group in advancedGroupedProperties" :key="group.label">
								<div v-if="hasVisibleProperties(group)" class="flex flex-col gap-3">
									<h3 class="m-0 text-base font-semibold text-contrast">
										{{ group.label }}
									</h3>
									<div class="flex flex-col gap-2">
										<template v-for="key in group.properties" :key="key">
											<div v-if="isPropertyVisible(key)" class="flex min-h-10 items-center gap-4">
												<span
													:id="`property-label-${key}`"
													v-tooltip="formatPropertyName(key)"
													class="min-w-0 flex-1 truncate font-semibold text-contrast"
												>
													{{ formatPropertyName(key) }}
												</span>

												<Toggle
													v-if="getPropertyDef(key).type === 'toggle'"
													:id="`server-property-${key}`"
													v-tooltip="advancedActionTooltip"
													class="shrink-0"
													:model-value="liveProperties[key] === 'true'"
													:aria-labelledby="`property-label-${key}`"
													:disabled="!canUseAdvancedSettings"
													@update:model-value="liveProperties[key] = $event ? 'true' : 'false'"
												/>
												<Input
													v-else-if="getPropertyDef(key).type === 'number'"
													:id="`server-property-${key}`"
													v-tooltip="advancedActionTooltip"
													:model-value="liveProperties[key]"
													type="number"
													placeholder="Type here..."
													wrapper-class="w-[100px] shrink-0"
													input-class="text-right"
													:aria-labelledby="`property-label-${key}`"
													:disabled="!canUseAdvancedSettings"
													@update:model-value="liveProperties[key] = String($event)"
												/>
												<Chips
													v-else-if="getPropertyDef(key).type === 'select'"
													v-model="liveProperties[key]"
													:items="getSelectOptions(key)"
													:disabled-items="canUseAdvancedSettings ? [] : getSelectOptions(key)"
													:disabled-tooltip="advancedActionTooltip"
												/>
												<Input
													v-else
													:id="`server-property-${key}`"
													v-model="liveProperties[key]"
													v-tooltip="advancedActionTooltip"
													:type="getPropertyDef(key).type === 'secret' ? 'password' : 'text'"
													:autocomplete="
														getPropertyDef(key).type === 'secret' ? 'new-password' : undefined
													"
													placeholder="Type here..."
													wrapper-class="w-[320px] max-w-[65%] shrink-0"
													:aria-labelledby="`property-label-${key}`"
													:disabled="!canUseAdvancedSettings"
												/>
											</div>
										</template>
									</div>
								</div>
							</template>
							<div v-if="!source.showAllProperties">
								All other properties can be edited in server.properties via the
								<AutoLink
									class="goto-link !inline-block"
									:to="filesTabLink"
									@click="onFilesTabLinkClick"
								>
									Files tab </AutoLink
								>.
							</div>
						</div>
					</Accordion>

					<div
						v-if="hasNoResults"
						class="flex flex-col items-center gap-2 py-8 text-center text-secondary"
					>
						<SearchIcon class="size-10" />
						<span class="font-display text-lg font-semibold text-contrast"
							>No properties found</span
						>
						<span>No properties match "{{ searchInput }}".</span>
					</div>
				</div>
			</div>
		</div>
		<div v-else class="flex h-full w-full items-center justify-center">
			<SpinnerIcon class="animate-spin" />
		</div>

		<SaveBanner
			:has-errors="motdBlocksSave"
			:is-visible="hasUnsavedChanges || isUpdating"
			:server-id="source.serverId"
			:is-updating="isUpdating || source.busy.value"
			:restart="source.canRestart.value"
			:restart-action="source.restart"
			:save="saveProperties"
			:reset="resetProperties"
		/>
	</div>
</template>

<script setup lang="ts">
import type { Archon } from '@modrinth/api-client'
import { SearchIcon, SpinnerIcon } from '@modrinth/assets'
import { isStaff } from '@modrinth/utils'
import { useMutation, useQuery, useQueryClient } from '@tanstack/vue-query'
import Fuse from 'fuse.js'
import { computed, ref, watch } from 'vue'

import {
	Accordion,
	Admonition,
	AutoLink,
	Chips,
	InlineValidationMessage,
	Input,
	SearchInput,
	Toggle,
} from '#ui/components'
import SaveBanner from '#ui/components/servers/SaveBanner.vue'
import { defineMessages, useVIntl } from '#ui/composables/i18n'
import { injectServerSettings } from '#ui/layouts/shared/server-settings'
import { useServerPropertiesSource } from '#ui/layouts/shared/server-settings/providers/server-properties'
import { injectAuth, injectNotificationManager } from '#ui/providers'
import { commonMessages } from '#ui/utils/common-messages'
import { validateProfanity } from '#ui/utils/profanity-check'

const { addNotification } = injectNotificationManager()
const auth = injectAuth(null)
const { formatMessage } = useVIntl()
const messages = defineMessages({
	motdProfanity: {
		id: 'hosting.settings.properties.motd-profanity',
		defaultMessage:
			"Due to Minecraft Usage Guidelines, your server's MOTD cannot contain profanity. Detected: “{value}”.",
	},
	motdProfanitySaveError: {
		id: 'hosting.settings.properties.motd-profanity-save-error',
		defaultMessage:
			"Due to Minecraft Usage Guidelines, your server's MOTD cannot contain profanity. Detected: “{value}”",
	},
})
const source = useServerPropertiesSource()
const queryClient = useQueryClient()
const canUseAdvancedSettings = source.canEdit
const advancedActionTooltip = source.editDeniedMessage
const filesTabLink = source.filesTabLink
const missingPropertiesBody =
	"Some expected properties are missing from your server.properties - this usually means the server hasn't completed its first startup yet."
const serverSettings = injectServerSettings(null)

const searchInput = ref('')

function onFilesTabLinkClick() {
	serverSettings?.closeModal?.()
}

type PropertyDef =
	| { type: 'toggle' }
	| { type: 'number' }
	| { type: 'text' }
	| { type: 'secret' }
	| { type: 'select'; options: string[] }

const KNOWN_PROPERTIES: Record<string, PropertyDef> = {
	allow_cheats: { type: 'toggle' },
	allow_flight: { type: 'toggle' },
	difficulty: { type: 'text' },
	enforce_whitelist: { type: 'toggle' },
	force_gamemode: { type: 'toggle' },
	gamemode: { type: 'text' },
	generate_structures: { type: 'toggle' },
	generator_settings: { type: 'text' },
	hardcore: { type: 'toggle' },
	level_seed: { type: 'text' },
	level_type: { type: 'text' },
	max_players: { type: 'number' },
	max_tick_time: { type: 'number' },
	motd: { type: 'text' },
	pause_when_empty_seconds: { type: 'number' },
	player_idle_timeout: { type: 'number' },
	require_resource_pack: { type: 'toggle' },
	resource_pack: { type: 'text' },
	resource_pack_id: { type: 'text' },
	resource_pack_sha1: { type: 'text' },
	simulation_distance: { type: 'number' },
	spawn_protection: { type: 'number' },
	sync_chunk_writes: { type: 'toggle' },
	view_distance: { type: 'number' },
	white_list: { type: 'toggle' },
}

const PERMISSION_LEVELS = ['1', '2', '3', '4']

const OTHER_PROPERTY_TYPES: Record<string, PropertyDef> = {
	accepts_transfers: { type: 'toggle' },
	allow_nether: { type: 'toggle' },
	broadcast_console_to_ops: { type: 'toggle' },
	broadcast_rcon_to_ops: { type: 'toggle' },
	enable_command_block: { type: 'toggle' },
	enable_jmx_monitoring: { type: 'toggle' },
	enable_query: { type: 'toggle' },
	enable_rcon: { type: 'toggle' },
	enable_status: { type: 'toggle' },
	enforce_secure_profile: { type: 'toggle' },
	hide_online_players: { type: 'toggle' },
	log_ips: { type: 'toggle' },
	online_mode: { type: 'toggle' },
	prevent_proxy_connections: { type: 'toggle' },
	pvp: { type: 'toggle' },
	spawn_animals: { type: 'toggle' },
	spawn_monsters: { type: 'toggle' },
	spawn_npcs: { type: 'toggle' },
	use_native_transport: { type: 'toggle' },
	entity_broadcast_range_percentage: { type: 'number' },
	max_chained_neighbor_updates: { type: 'number' },
	max_world_size: { type: 'number' },
	network_compression_threshold: { type: 'number' },
	query_port: { type: 'number' },
	rate_limit: { type: 'number' },
	rcon_port: { type: 'number' },
	server_port: { type: 'number' },
	function_permission_level: { type: 'select', options: PERMISSION_LEVELS },
	op_permission_level: { type: 'select', options: PERMISSION_LEVELS },
}

function normalizePropertyKey(key: string): string {
	return key.replace(/[-.]/g, '_')
}

function getPropertyDef(key: string): PropertyDef {
	const known = KNOWN_PROPERTIES[key]
	if (known) return known
	const normalized = normalizePropertyKey(key)
	const other = OTHER_PROPERTY_TYPES[normalized]
	if (other) return other
	if (/password|secret/.test(normalized)) return { type: 'secret' }
	return { type: 'text' }
}

function getSelectOptions(key: string): string[] {
	const def = getPropertyDef(key)
	return def.type === 'select' ? def.options : []
}

const ADVANCED_GROUPS = [
	{
		label: 'Performance',
		keys: [
			'view_distance',
			'simulation_distance',
			'sync_chunk_writes',
			'max_tick_time',
			'player_idle_timeout',
			'pause_when_empty_seconds',
		],
	},
	{
		label: 'Resource Pack',
		keys: ['resource_pack', 'resource_pack_id', 'resource_pack_sha1', 'require_resource_pack'],
	},
]

type CombinedGamemode = 'survival' | 'creative' | 'hardcore'
const gamemodeItems: CombinedGamemode[] = ['survival', 'creative', 'hardcore']
const difficultyItems = ['peaceful', 'easy', 'normal', 'hard']

function capitalize(str: string): string {
	return str.charAt(0).toUpperCase() + str.slice(1)
}

const queryKey = source.queryKey

const { data: propsData } = useQuery({
	queryKey,
	queryFn: source.load,
	enabled: source.enabled,
})

function flattenProperties(data: Archon.Content.v1.PropertiesFields): Record<string, string> {
	const result: Record<string, string> = {}
	if (data.known) {
		for (const [key, value] of Object.entries(data.known)) {
			if (value != null) result[key] = value
		}
	}
	if (data.custom) {
		for (const [key, value] of Object.entries(data.custom)) {
			if (value != null) result[key] = value
		}
	}
	return result
}

const liveProperties = ref<Record<string, string>>({})
const originalProperties = ref<Record<string, string>>({})
const motdValidation = computed(() => validateProfanity(liveProperties.value.motd ?? ''))
const motdBlocksSave = computed(
	() =>
		source.checksMotd &&
		!motdValidation.value.valid &&
		!(auth?.user.value && isStaff(auth.user.value)),
)
const detectedMotdProfanity = computed(() =>
	[...new Set(motdValidation.value.matches.map((match) => match.rawText))].join(', '),
)
const motdValidationMessage = computed(() =>
	motdValidation.value.valid || !source.checksMotd
		? undefined
		: formatMessage(messages.motdProfanity, { value: detectedMotdProfanity.value }),
)
let previousSpawnProtection = '16'

function syncFormFromData() {
	if (!propsData.value) return
	const flat = flattenProperties(propsData.value)
	liveProperties.value = { ...flat }
	originalProperties.value = { ...flat }
	const sp = flat.spawn_protection
	if (sp && sp !== '0') {
		previousSpawnProtection = sp
	}
}

const hasNoProperties = computed(() => Object.keys(liveProperties.value).length === 0)

const hasUnsavedChanges = computed(() =>
	Object.keys(liveProperties.value).some(
		(key) => liveProperties.value[key] !== originalProperties.value[key],
	),
)

watch(
	propsData,
	(newData) => {
		if (newData && !hasUnsavedChanges.value) {
			syncFormFromData()
		}
	},
	{ immediate: true },
)

if (source.reloadTrigger) {
	watch(source.reloadTrigger, () => {
		queryClient.invalidateQueries({ queryKey: queryKey.value })
	})
}

const combinedGamemode = computed<CombinedGamemode>({
	get() {
		if (liveProperties.value.hardcore === 'true') return 'hardcore'
		if (liveProperties.value.gamemode === 'creative') return 'creative'
		return 'survival'
	},
	set(value) {
		if (value === 'hardcore') {
			liveProperties.value.gamemode = 'survival'
			liveProperties.value.hardcore = 'true'
			liveProperties.value.difficulty = 'hard'
		} else {
			liveProperties.value.gamemode = value
			liveProperties.value.hardcore = 'false'
		}
	},
})

const selectedDifficulty = computed({
	get: () => liveProperties.value.difficulty ?? 'normal',
	set: (v: string) => {
		liveProperties.value.difficulty = v
	},
})

const whitelistEnabled = computed({
	get: () => liveProperties.value.white_list === 'true',
	set: (v: boolean) => {
		liveProperties.value.white_list = v ? 'true' : 'false'
		liveProperties.value.enforce_whitelist = v ? 'true' : 'false'
	},
})

const spawnProtectionEnabled = computed({
	get: () => {
		const val = liveProperties.value.spawn_protection
		return val !== undefined && val !== '0'
	},
	set: (enabled: boolean) => {
		if (enabled) {
			liveProperties.value.spawn_protection = previousSpawnProtection || '16'
		} else {
			previousSpawnProtection = liveProperties.value.spawn_protection || '16'
			liveProperties.value.spawn_protection = '0'
		}
	},
})

function buildPatch(): Archon.Content.v1.PatchPropertiesFields {
	const known: Record<string, string> = {}
	const custom: Record<string, string> = {}

	for (const key of Object.keys(liveProperties.value)) {
		if (liveProperties.value[key] === originalProperties.value[key]) continue
		if (key in KNOWN_PROPERTIES) {
			known[key] = liveProperties.value[key]
		} else {
			custom[key] = liveProperties.value[key]
		}
	}

	const patch: Archon.Content.v1.PatchPropertiesFields = {}
	if (Object.keys(known).length > 0) {
		patch.known = known as Archon.Content.v1.KnownPropertiesFields
	}
	if (Object.keys(custom).length > 0) {
		patch.custom = custom
	}
	return patch
}

const { mutateAsync: savePropertiesMutation, isPending: isUpdating } = useMutation({
	mutationFn: () => source.save(buildPatch()),
	onSuccess: async () => {
		await queryClient.invalidateQueries({ queryKey: queryKey.value })
		syncFormFromData()
		addNotification({
			type: 'success',
			title: 'Server properties updated',
			text: source.saveSuccessText ?? 'Your server properties were successfully changed.',
		})
	},
	onError: (error) => {
		addNotification({
			type: 'error',
			title: 'Failed to update server properties',
			text: error instanceof Error ? error.message : 'An error occurred.',
		})
	},
})

async function saveProperties() {
	if (!canUseAdvancedSettings.value) return
	if (motdBlocksSave.value) {
		addNotification({
			type: 'error',
			title: formatMessage(commonMessages.errorNotificationTitle),
			text: formatMessage(messages.motdProfanitySaveError, {
				value: detectedMotdProfanity.value,
			}),
		})
		return false
	}
	await savePropertiesMutation()
}

function resetProperties() {
	syncFormFromData()
}

const SHOWN_ELSEWHERE = new Set([
	'allow_cheats',
	'allow_flight',
	'difficulty',
	'gamemode',
	'hardcore',
	'max_players',
	'motd',
	'spawn_protection',
	'white_list',
	...ADVANCED_GROUPS.flatMap((group) => group.keys),
])

const advancedGroupedProperties = computed(() => {
	const groups = ADVANCED_GROUPS.map((group) => ({
		label: group.label,
		properties: group.keys.filter((key) => key in liveProperties.value),
	}))
	if (source.showAllProperties) {
		groups.push({
			label: 'Other properties',
			properties: Object.keys(liveProperties.value)
				.filter((key) => !SHOWN_ELSEWHERE.has(key))
				.sort((a, b) => a.localeCompare(b)),
		})
	}
	return groups.filter((g) => g.properties.length > 0)
})

const fuse = computed(() => {
	const entries = Object.entries(liveProperties.value).map(([key, value]) => ({
		key,
		value: String(value),
	}))
	return new Fuse(entries, { keys: ['key', 'value'], threshold: 0.2 })
})

const filteredProperties = computed(() => {
	if (!searchInput.value?.trim()) return liveProperties.value
	const results = fuse.value.search(searchInput.value)
	return Object.fromEntries(results.map(({ item }) => [item.key, liveProperties.value[item.key]]))
})

const isSearchActive = computed(() => !!searchInput.value?.trim())
const hasNoResults = computed(
	() => isSearchActive.value && Object.keys(filteredProperties.value).length === 0,
)

function isPropertyVisible(key: string): boolean {
	if (!isSearchActive.value) return true
	return key in filteredProperties.value
}

function hasVisibleProperties(group: { properties: string[] }): boolean {
	return group.properties.some((key) => isPropertyVisible(key))
}

const hasVisibleAdvancedProperties = computed(() =>
	advancedGroupedProperties.value.some((group) => hasVisibleProperties(group)),
)

function formatPropertyName(name: string): string {
	return normalizePropertyKey(name)
		.split('_')
		.map((word) => word.charAt(0).toUpperCase() + word.slice(1))
		.join(' ')
}
</script>
