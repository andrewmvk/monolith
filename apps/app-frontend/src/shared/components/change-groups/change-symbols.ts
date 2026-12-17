import {
	ArrowDownIcon,
	ArrowLeftRightIcon,
	ArrowUpIcon,
	BanIcon,
	EyeIcon,
	EyeOffIcon,
	LockIcon,
	MinusIcon,
	PlusIcon,
	RefreshCwIcon,
	UserIcon,
} from '@modrinth/assets'
import { defineMessages } from '@modrinth/ui'
import type { Component } from 'vue'

import type { ChangeKind } from './change-groups'

export const changeMessages = defineMessages({
	added: { id: 'server-invites.changes.change-added', defaultMessage: 'Added' },
	updated: { id: 'server-invites.changes.change-updated', defaultMessage: 'Updated' },
	upgraded: { id: 'modpack-history.changes.change-upgraded', defaultMessage: 'Upgraded' },
	downgraded: { id: 'modpack-history.changes.change-downgraded', defaultMessage: 'Downgraded' },
	conflict: { id: 'modpack-history.changes.change-conflict', defaultMessage: 'Changed by both' },
	removed: { id: 'server-invites.changes.change-removed', defaultMessage: 'Removed' },
	yours: { id: 'server-invites.config.edited-by-you', defaultMessage: 'Edited by you' },
	kept: { id: 'server-invites.changes.change-kept', defaultMessage: 'Kept' },
	disabled: { id: 'modpack-history.changes.change-disabled', defaultMessage: 'Disabled' },
	enabled: { id: 'modpack-history.changes.change-enabled', defaultMessage: 'Enabled' },
	inapplicable: {
		id: 'modpack-history.changes.change-inapplicable',
		defaultMessage: 'Does not apply',
	},
})

interface ChangeSymbol {
	icon: Component
	tone: string
	label: (typeof changeMessages)[ChangeKind]
}

export const changeSymbols: Record<ChangeKind, ChangeSymbol> = {
	added: { icon: PlusIcon, tone: 'text-green', label: changeMessages.added },
	updated: { icon: RefreshCwIcon, tone: 'text-blue', label: changeMessages.updated },
	upgraded: { icon: ArrowUpIcon, tone: 'text-green', label: changeMessages.upgraded },
	downgraded: { icon: ArrowDownIcon, tone: 'text-orange', label: changeMessages.downgraded },
	conflict: { icon: ArrowLeftRightIcon, tone: 'text-orange', label: changeMessages.conflict },
	removed: { icon: MinusIcon, tone: 'text-red', label: changeMessages.removed },
	yours: { icon: UserIcon, tone: 'text-orange', label: changeMessages.yours },
	kept: { icon: LockIcon, tone: 'text-secondary', label: changeMessages.kept },
	disabled: { icon: EyeOffIcon, tone: 'text-orange', label: changeMessages.disabled },
	enabled: { icon: EyeIcon, tone: 'text-green', label: changeMessages.enabled },
	inapplicable: { icon: BanIcon, tone: 'text-secondary', label: changeMessages.inapplicable },
}
