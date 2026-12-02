import type { InjectionKey, Slots } from 'vue'

/**
 * The table's own slots, provided to its rows so they can render `itemTitleBadges`,
 * `itemButtonsLeft` and `itemButtonsRight` without receiving them as props. Rows then keep a
 * props-only interface, which lets Vue skip a row whose inputs did not change.
 */
export const contentCardTableSlotsKey: InjectionKey<Slots> = Symbol('contentCardTableSlots')
