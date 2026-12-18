<script setup lang="ts">
import { ref, watch, computed } from "vue";
import type { QueueOperation } from "@lumo/client-runtime";
const props = defineProps<{
  goal: { version: string; objective: string | null };
  disabled: boolean;
}>();
const emit = defineEmits<{ operate: [QueueOperation] }>();
const value = ref(""),
  base = ref(""),
  saving = ref<string | null>();
const stale = computed(() => base.value !== props.goal.version);
function edit() {
  value.value = props.goal.objective ?? "";
  base.value = props.goal.version;
  saving.value = undefined;
}
function submit(objective: string | null) {
  if (props.disabled || stale.value) return;
  saving.value = objective;
  emit("operate", { kind: "goal", objective, version: base.value });
}
watch(
  () => props.goal.version,
  () => {
    if (saving.value === props.goal.objective) base.value = "";
    saving.value = undefined;
  },
);
</script>
<template>
  <section :class="$style.goal" aria-label="对话目标">
    <strong>对话目标</strong>
    <p>{{ goal.objective ?? "尚未设置" }}</p>
    <button type="button" v-if="!base" :disabled="disabled" @click="edit">
      {{ goal.objective ? "编辑目标" : "设置目标" }}
    </button>
    <template v-else>
      <p>
        目标说明会随之后的普通请求发送给
        Agent。设置或清除不会启动任务，也不会改变已排队的请求。
      </p>
      <label
        >目标说明<textarea v-model="value" rows="3" :disabled="disabled" />
      </label>
      <p v-if="stale" role="alert">
        其他窗口已更改目标。你的修改仍在，请核对后再保存。<button
          type="button"
          @click="base = goal.version"
        >
          已核对新目标
        </button>
      </p>
      <button
        type="button"
        :disabled="
          disabled || stale || !value.trim() || value.trim() === goal.objective
        "
        @click="submit(value.trim())"
      >
        保存目标
      </button>
      <button
        type="button"
        v-if="goal.objective"
        :disabled="disabled || stale"
        @click="submit(null)"
      >
        清除目标
      </button>
      <button type="button" :disabled="disabled" @click="base = ''">
        取消编辑目标
      </button>
    </template>
  </section>
</template>
<style module>
.goal {
  margin: 12px 0;
  overflow-wrap: anywhere;
}
.goal p {
  white-space: pre-wrap;
  margin: 5px 0;
}
.goal textarea {
  display: block;
  width: 100%;
  box-sizing: border-box;
}
</style>
