<template>
  <p @click="remove">{{ label }}</p>
</template>

<script setup lang="ts">
defineProps<{ label: string }>();
const emit = defineEmits<{ remove: [] }>();
const remove = () => emit('remove');
</script>
