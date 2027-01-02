<template>
  <div class="card  wide" @click="open">
    <card-title :text="title()">{{ $t("card") }}</card-title>
    <button type=button @click.stop="count.value++">+</button>
    <slot name="footer" :total="count" />
  </div>
</template>

<script>
import CardTitle from "./CardTitle.vue";
import { save } from "../api.js";

export default {
    name: "InfoCard",
    components: { CardTitle },
    props: { id: { type: Number, required: true } },
    data() {
        return { count: { value: 0 } };
    },
    computed: {
        title() {
            return this.id.toString();
        },
    },
    watch: {
        id: function (next) {
            this.load(next);
        },
    },
    methods: {
        open() {
            save(this.id);
        },
        load: async (id) => fetchCard(id),
    },
};
</script>

<i18n lang="json">
{ "en": { "card": "<b>Card</b>" } }
</i18n>
