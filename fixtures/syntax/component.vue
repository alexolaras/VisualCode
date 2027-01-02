<script lang="ts">
export interface Row { id: number }
export default { inheritAttrs: false }
</script>

<script setup lang="ts">
import { computed, ref } from 'vue'
import BaseTable, { type Column } from './BaseTable.vue'
import { useRows } from '../composables/useRows'

const props = withDefaults(defineProps<{ columns: Column[]; dense?: boolean }>(), { dense: false })
const emit = defineEmits<{ select: [row: Row] }>()

const { rows, reload } = useRows()
const filter = ref('')
const visible = computed(() => rows.value.filter((row) => matches(row, filter.value)))

function matches(row: Row, text: string): boolean {
  return String(row.id).includes(text)
}

const onSelect = (row: Row) => emit('select', row)
defineExpose({ reload })
</script>

<!-- A <Comment> is not a component. -->
<template>
  <BaseTable
    v-model:filter="filter"
    :class="{ dense: props.dense, empty: isEmpty(visible) }"
    :columns
    @row-click="onSelect"
    @keydown.enter.prevent="reload(); focusFirst()"
    @update:page='(page) => goTo(page, "x")'
  >
    <template #header="{ title }">
      <h1 v-if="visible.length > 0 && title" title="Not {{ code }}">{{ formatTitle(title) }}</h1>
      <Menu.Item v-else :[dynamicName]="lookup('a b')" />
    </template>
    <template v-for="(row, index) in sorted(visible)" :key="row.id">
      <row-view v-if="index < limit()" :row="row as Row" @remove="api.rows.remove" />
      <p v-else-if="row.id">{{ index < 9 ? pad(index) : index }} rows & more</p>
    </template>
    <!-- <Hidden :a="b()" /> -->
    <svg><linearGradient id="g" /></svg>
    <input :value="filter" disabled @input="filter = $event.target.value">
  </BaseTable>
</template>

<style scoped>
.dense > .row { content: "<Fake />"; }
</style>
