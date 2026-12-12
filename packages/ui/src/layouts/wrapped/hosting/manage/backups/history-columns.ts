import { computed, type MaybeRefOrGetter, toValue } from 'vue'

import type { TableColumn } from '#ui/components/base/Table.vue'
import { defineMessages, useVIntl } from '#ui/composables/i18n'
import { commonMessages } from '#ui/utils/common-messages'

const messages = defineMessages({
	nameColumn: {
		id: 'servers.backups.history.column.name',
		defaultMessage: 'Name',
	},
	createdColumn: {
		id: 'servers.backups.history.column.created',
		defaultMessage: 'Created',
	},
	createdByColumn: {
		id: 'servers.backups.history.column.created-by',
		defaultMessage: 'Created by',
	},
	sizeColumn: {
		id: 'servers.backups.history.column.size',
		defaultMessage: 'Size',
	},
})

/** The columns of the backup history, shared by the table and its skeleton. */
export function useBackupHistoryColumns(showSize: MaybeRefOrGetter<boolean>) {
	const { formatMessage } = useVIntl()
	return computed<TableColumn<'name' | 'created' | 'createdBy' | 'actions'>[]>(() => [
		{
			key: 'name',
			label: formatMessage(messages.nameColumn),
			enableSorting: true,
			cellClass: 'pr-4',
		},
		{
			key: 'created',
			label: formatMessage(messages.createdColumn),
			width: 'max(8rem, 20%)',
			enableSorting: true,
			defaultSortDirection: 'desc',
			cellClass: 'pr-4',
		},
		{
			key: 'createdBy',
			label: formatMessage(toValue(showSize) ? messages.sizeColumn : messages.createdByColumn),
			width: 'max(10rem, 22%)',
			cellClass: 'pr-4',
		},
		{
			key: 'actions',
			label: formatMessage(commonMessages.actionsLabel),
			width: '10.5rem',
			align: 'right',
		},
	])
}
