<script setup lang="ts">
import CartLine from './components/CartLine.vue';
import OldButton from './components/OldButton.vue';
import { describe, type Item } from './cart';

const items: Item[] = [{ name: 'a' }];

function addOne() {
  items.push({ name: 'b' });
}
</script>

<template>
  <CartLine v-for="item in items" :label="describe(item)" @remove="addOne()" />
  <old-button @press="addOne">Add</old-button>
</template>
