<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  reminders,
  type ThreadView,
  type Reminder,
} from "@lumo/client-runtime";
const props = defineProps<{
  threads: ThreadView[];
  online: boolean;
  scope: string;
}>();
const emit = defineEmits<{ locate: [Reminder] }>();
const labels = {
  approval: "待审批",
  question: "待回答",
  completed: "任务完成",
  failed: "任务失败",
};
const names = Object.keys(labels) as Reminder["kind"][];
const enabled = ref([...names]);
const warning = ref(false);
const key = "lumo.inbox." + props.scope;
try {
  const stored: unknown = JSON.parse(sessionStorage.getItem(key) ?? "null");
  if (Array.isArray(stored))
    enabled.value = names.filter((n) => stored.includes(n));
} catch {
  warning.value = true;
}
watch(enabled, () => {
  try {
    sessionStorage.setItem(key, JSON.stringify(enabled.value));
    warning.value = false;
  } catch {
    warning.value = true;
  }
});
const items = computed(() =>
  reminders(props.threads).filter((n) => enabled.value.includes(n.kind)),
);
const pending = (n: Reminder) => n.kind === "approval" || n.kind === "question";
const requests = computed(() => items.value.filter(pending));
const reports = computed(() => items.value.filter((n) => !pending(n)));
</script>
<template>
  <details :class="$style.inbox">
    <summary>
      任务提醒 · 待处理 {{ requests.length }} · 结果 {{ reports.length }}
    </summary>
    <p>仅显示当前工作台可见的运行。点击提醒只定位，审批和回答需另行提交。</p>
    <p v-if="!online">离线，提醒可能已过期。</p>
    <fieldset>
      <legend>本窗口显示</legend>
      <label v-for="kind in names" :key="kind"
        ><input type="checkbox" v-model="enabled" :value="kind" />{{
          labels[kind]
        }}</label
      >
    </fieldset>
    <p v-if="warning">当前窗口无法保存提醒偏好。</p>
    <div :class="$style.rows">
      <button
        type="button"
        v-for="n in [...requests, ...reports]"
        :key="n.id"
        :disabled="!online"
        @click="emit('locate', n)"
      >
        {{ labels[n.kind] }} · 对话 {{ n.threadId.slice(0, 8) }} · 运行
        {{ n.runId.slice(0, 8) }}
      </button>
    </div>
  </details>
</template>
<style module>
.inbox {
  margin: 12px 0;
  font-size: 14px;
}
.inbox fieldset {
  border: 0;
  padding: 0;
  margin: 0 0 10px;
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.inbox label {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}
.inbox input {
  width: auto;
}
.rows {
  display: grid;
  gap: 6px;
  max-height: 14rem;
  overflow: auto;
}
.rows button {
  text-align: left;
  overflow-wrap: anywhere;
}
</style>
