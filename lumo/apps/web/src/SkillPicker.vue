<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowRef } from "vue";
import {
  RequestFailure,
  type client,
  type Hello,
  type ProjectFile,
} from "@lumo/client-runtime";
const props = defineProps<{
  api: ReturnType<typeof client>;
  host: Hello;
  threadId: string;
  files: ProjectFile[];
  disabled: boolean;
  revision: number;
}>();
const emit = defineEmits<{ change: [ProjectFile[]]; expired: [] }>();
const catalog = shallowRef<Awaited<ReturnType<typeof props.api.skills>>>();
const search = ref(""),
  error = ref(""),
  busy = ref(false),
  open = ref(false);
let active = true;
onBeforeUnmount(() => {
  active = false;
});
const items = computed(
  () =>
    catalog.value?.items.filter((x) =>
      [x.source, x.name, x.description]
        .join(" ")
        .toLowerCase()
        .includes(search.value.trim().toLowerCase()),
    ) ?? [],
);
function selected(key: string) {
  return props.files.some((f) => f.attachment?.skill?.key === key);
}
async function load(key?: string) {
  if (busy.value || props.disabled) return;
  if (key && selected(key)) {
    emit(
      "change",
      props.files.filter((f) => f.attachment?.skill?.key !== key),
    );
    return;
  }
  const revision = props.revision;
  busy.value = true;
  error.value = "";
  try {
    const result = await props.api.skills(props.host, props.threadId, key);
    if (!active) return;
    catalog.value = result;
    if (result.file) {
      if (props.disabled || props.revision !== revision)
        throw Error("草稿已变化，请重新选择");
      if (
        props.files.length >= 8 ||
        props.files.reduce(
          (n, f) => n + Number(f.attachment?.size ?? 0),
          Number(result.file.attachment?.size),
        ) > 2097152
      )
        throw Error("技能、引用与附件合计最多 8 项，附件和技能共 2 MiB");
      emit("change", [...props.files, result.file]);
    }
  } catch (e) {
    if (e instanceof RequestFailure && ["origin", "session"].includes(e.code))
      emit("expired");
    else error.value = e instanceof Error ? e.message : "无法读取技能";
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <section :class="$style.picker" aria-label="单次技能">
    <button
      type="button"
      :aria-expanded="open"
      :disabled="disabled || busy"
      @click="
        open = !open;
        if (open && !catalog) load();
      "
    >
      {{ open ? "收起技能" : "选择技能" }}
    </button>
    <template v-if="open">
      <p>
        仅本次请求使用。发送前请预览指令。将发送已选的 SKILL.md
        快照，不包含配套脚本。
      </p>
      <label
        >搜索技能<input
          type="search"
          v-model="search"
          placeholder="名称、说明或来源"
      /></label>
      <button type="button" :disabled="busy || disabled" @click="load()">
        刷新技能
      </button>
      <p v-if="error" role="alert">{{ error }}</p>
      <p v-if="busy" role="status">读取中…</p>
      <details v-if="catalog?.warnings.length">
        <summary>{{ catalog.warnings.length }} 项扫描提示</summary>
        <p v-for="(w, i) in catalog.warnings" :key="i">{{ w }}</p>
      </details>
      <p v-if="catalog && !items.length">未找到匹配的技能</p>
      <div :class="$style.list">
        <label v-for="x in items" :key="x.key"
          ><input
            type="checkbox"
            :checked="selected(x.key)"
            :disabled="disabled || busy"
            @click.prevent="load(x.key)"
          />
          {{ x.name }} · {{ x.source }}<small>{{ x.description }}</small></label
        >
      </div>
    </template>
  </section>
</template>
<style module>
.picker {
  margin: 8px 0;
  overflow-wrap: anywhere;
}
.picker input[type="search"] {
  max-width: 100%;
}
.list {
  max-height: 16rem;
  overflow: auto;
}
.list label,
.list small {
  display: block;
  padding: 5px;
}
.list small {
  color: var(--dim);
}
</style>
