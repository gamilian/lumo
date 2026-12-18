<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type { ThreadView, QueueOperation } from "@lumo/client-runtime";
const props = defineProps<{
  threads: ThreadView[];
  current?: ThreadView | undefined;
  disabled: boolean;
}>();
const emit = defineEmits<{
  select: [id: string];
  operate: [operation: QueueOperation];
}>();
const search = ref(""),
  archived = ref(false),
  title = ref(""),
  editing = ref(false),
  revision = ref("");
const matches = computed(() => {
  const needle = search.value.trim().toLocaleLowerCase();
  const contains = (value?: string | null) =>
    value?.toLocaleLowerCase().includes(needle);
  return props.threads
    .filter(
      (t) =>
        !!t.library?.archived === archived.value &&
        (!needle ||
          contains(t.library?.title) ||
          contains(t.id) ||
          contains(t.instance) ||
          contains(t.model) ||
          contains(t.project) ||
          t.runs.some((r) => contains(r.prompt) || contains(r.output))),
    )
    .sort((a, b) => Number(!!b.library?.pinned) - Number(!!a.library?.pinned));
});
watch(
  () => props.current?.id,
  () => {
    editing.value = false;
  },
);
watch(
  () => props.current?.library?.title,
  (v) => {
    if (v === title.value.trim()) editing.value = false;
  },
);
function rename() {
  const l = props.current?.library;
  if (!l) return;
  title.value = l.title;
  revision.value = l.revision;
  editing.value = true;
}
function change(field: string, value: string) {
  const l = props.current?.library;
  if (!l) return;
  emit("operate", {
    kind: "organize",
    field,
    value,
    revision: field === "title" ? revision.value : l.revision,
  });
}
</script>
<template>
  <section aria-label="对话管理" :class="$style.library">
    <div :class="$style.row">
      <input
        v-model="search"
        type="search"
        aria-label="搜索对话"
        placeholder="标题、项目、编号或最近 30 轮内容"
      /><button @click="archived = !archived">
        {{ archived ? "查看活跃对话" : "查看归档" }} ·
        {{ threads.filter((t) => !!t.library?.archived !== archived).length }}
      </button>
    </div>
    <label for="thread"
      >{{ archived ? "归档对话" : "当前对话" }} · {{ matches.length }}</label
    >
    <select
      id="thread"
      :value="matches.some((t) => t.id === current?.id) ? current?.id : ''"
      @change="emit('select', ($event.target as HTMLSelectElement).value)"
    >
      <option
        v-if="!matches.some((t) => t.id === current?.id)"
        disabled
        value=""
      >
        {{ matches.length ? "选择对话" : "没有匹配的对话" }}
      </option>
      <option v-for="t in matches" :key="t.id" :value="t.id">
        {{ t.library?.pinned ? "★ " : ""
        }}{{ t.liveScope ? "飞书长连接 · " : t.replayScope ? "飞书回放 · " : ""
        }}{{ t.instance ? t.instance + " · " : ""
        }}{{ t.library?.title || t.project || "Scratch" }} ·
        {{ t.id.slice(0, 8) }}{{ t.settlement?.settledAt ? " · 已结项" : "" }}
      </option>
    </select>
    <template v-if="current?.library">
      <strong
        >正在查看 ·
        {{ current.library.title || current.project || "Scratch" }} ·
        {{ current.id.slice(0, 8)
        }}{{ current.library.archived ? " · 已归档" : "" }}</strong
      >
      <div :class="$style.row">
        <button @click="rename">重命名</button
        ><button
          :disabled="disabled"
          @click="change('pin', current.library.pinned ? 'no' : 'yes')"
        >
          {{ current.library.pinned ? "取消置顶" : "置顶" }}</button
        ><button
          :disabled="disabled"
          @click="change('archive', current.library.archived ? 'no' : 'yes')"
        >
          {{ current.library.archived ? "恢复对话" : "归档对话" }}
        </button>
      </div>
      <div v-if="editing" :class="$style.row">
        <input
          aria-label="对话标题"
          v-model="title"
          maxlength="100"
          placeholder="留空恢复默认名称"
        /><button
          :disabled="
            disabled ||
            revision !== current.library.revision ||
            title.trim() === current.library.title
          "
          @click="change('title', title)"
        >
          保存标题</button
        ><button @click="editing = false">取消</button>
      </div>
      <small v-if="editing && revision !== current.library.revision"
        >对话已变化，请保留输入后重新点击重命名。</small
      >
      <small v-if="current.library.archived"
        >归档保留任务和队列。新消息受理后自动恢复。</small
      >
    </template>
  </section>
</template>
<style module>
.library {
  display: grid;
  gap: 8px;
  min-width: 0;
  grid-template-columns: minmax(0, 1fr);
  overflow-wrap: anywhere;
  font-size: 14px;
  margin: 10px 0;
}
.row {
  display: flex;
  gap: 8px;
  align-items: center;
  flex-wrap: wrap;
}
.row input {
  flex: 1 1 140px;
  min-width: 0;
  padding: 9px;
  border: 1px solid var(--border);
  border-radius: 8px;
  font: inherit;
}
</style>
