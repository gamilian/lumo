<script setup lang="ts">
import { computed, ref } from "vue";
import type { GitEntry, GitChanges, ProjectFile } from "@lumo/client-runtime";
const props = defineProps<{
  page: GitChanges;
  entry: GitEntry;
  repository: string;
  files: ProjectFile[];
  disabled: boolean;
}>();
const emit = defineEmits<{ reference: [ProjectFile] }>();
const blockIndex = ref(0),
  start = ref(Number(props.page.lines[0]!.start)),
  end = ref(start.value);
const block = computed(() => props.page.lines[blockIndex.value]!);
function choose(i: number, n?: number) {
  blockIndex.value = i;
  start.value = end.value = n ?? Number(block.value.start);
}
function pick(row: number) {
  const i = props.page.lines.findIndex(
    (b) =>
      row >= Number(b.row) &&
      row - Number(b.row) <= Number(b.end) - Number(b.start),
  );
  if (i >= 0) {
    const b = props.page.lines[i]!;
    choose(i, Number(b.start) + row - Number(b.row));
  }
}
defineExpose({ pick });
const valid = computed(
  () =>
    Number.isInteger(start.value) &&
    Number.isInteger(end.value) &&
    start.value >= Number(block.value.start) &&
    end.value >= start.value &&
    end.value <= Number(block.value.end),
);
const existing = computed(() =>
  props.files.find(
    (f) =>
      f.repository === props.repository &&
      f.diff?.key === props.entry.key &&
      f.diff.old === block.value.old &&
      f.diff.start === String(start.value) &&
      f.diff.end === String(end.value),
  ),
);
const full = computed(() => !existing.value && props.files.length >= 8);
function add() {
  const { page, entry, repository } = props;
  if (props.disabled || !valid.value || full.value || !page.digest) return;
  emit("reference", {
    repository,
    path: entry.path,
    original: false,
    version: page.version,
    digest: page.digest,
    diff: {
      key: entry.key,
      head: page.head,
      previous: entry.previous,
      staged: entry.layer === "index",
      old: block.value.old,
      start: String(start.value),
      end: String(end.value),
    },
  });
}
</script>
<template>
  <div :class="$style.range" role="group" aria-label="引用差异行">
    <label
      >变更区间<select
        :value="blockIndex"
        @change="choose(Number(($event.target as HTMLSelectElement).value))"
      >
        <option v-for="(b, i) in page.lines" :value="i" :key="b.row">
          {{ b.old ? "旧侧删除" : "新侧新增" }} · {{ b.start }}–{{ b.end }} 行
        </option>
      </select></label
    >
    <label
      >起始行<input
        type="number"
        v-model.number="start"
        :min="block.start"
        :max="block.end"
    /></label>
    <label
      >结束行<input
        type="number"
        v-model.number="end"
        :min="block.start"
        :max="block.end"
    /></label>
    <button type="button" :disabled="disabled || !valid || full" @click="add">
      {{ existing ? "更新差异引用" : "引用差异到草稿" }}
    </button>
    <small role="status">{{
      full
        ? "已有 8 项引用，请先移除一项。"
        : !valid
          ? "行号须在同一变更区间内，结束行不能早于起始行。"
          : "点击补丁左侧行号可选择单行。发送时附上路径、比较范围和行号。"
    }}</small>
  </div>
</template>
<style module>
.range {
  display: flex;
  align-items: end;
  flex-wrap: wrap;
  gap: 8px;
  margin: 10px 0;
}
.range label {
  display: grid;
  gap: 4px;
  min-width: 0;
  font-size: 13px;
}
.range input {
  width: 7em;
  max-width: 100%;
}
.range select {
  max-width: 100%;
}
.range small {
  width: 100%;
  color: var(--dim);
}
</style>
