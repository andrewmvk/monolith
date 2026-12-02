<script setup lang="ts">
import type { Labrinth } from '@modrinth/api-client'
import { ServerStackIcon } from '@modrinth/assets'
import { injectModrinthClient, ServersManagePageIndex } from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed } from 'vue'

import { config } from '@/config'
import AddSshServerForm from '@/features/ssh-servers/add-server-form.vue'
import { useSelfHostedServers } from '@/features/ssh-servers/use-self-hosted-servers'
import { useRootBreadcrumb } from '@/shared/breadcrumbs'

const stripePublishableKey = (config.stripePublishableKey as string) || ''

const client = injectModrinthClient()

useRootBreadcrumb({
	slot: 'root',
	id: 'servers',
	label: 'Hosting',
	to: '/hosting/manage/',
	visual: { type: 'icon', component: ServerStackIcon },
})

const { data: products } = useQuery({
	queryKey: ['billing', 'products'],
	queryFn: () => client.labrinth.billing_internal.getProducts(),
})

const resolvedProducts = computed<Labrinth.Billing.Internal.Product[]>(() => products.value ?? [])

const { servers: selfHostedServers, loading: selfHostedLoading } = useSelfHostedServers()
</script>

<template>
	<ServersManagePageIndex
		:stripe-publishable-key="stripePublishableKey"
		:products="resolvedProducts"
		:self-hosted-servers="selfHostedServers"
		:self-hosted-loading="selfHostedLoading"
	>
		<template #custom-server="{ hide, setBusy }">
			<AddSshServerForm @busy="setBusy" @cancel="hide" @saved="hide" />
		</template>
	</ServersManagePageIndex>
</template>
