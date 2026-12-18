<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  type client,
  type Hello,
  type GitChanges,
  type GitEntry,
} from "@lumo/client-runtime";
import { useGitReceipt } from "./useGitReceipt";
const props = defineProps<{
  host: Hello;
  api: ReturnType<typeof client>;
  threadId: string;
  repository: string;
  expected: string | undefined;
  page: GitChanges | undefined;
  entry: GitEntry | undefined;
  opened: boolean;
  disabled: boolean;
}>();
const emit = defineEmits<{ expired: []; refresh: []; locked: [boolean] }>();
const review = ref(false);
const { pending, receipt, busy, error, missing, locked, send, read } =
  useGitReceipt("stage", props, emit, props.api.readStage);
const unstage = computed(() => props.entry?.layer === "index");
const action = computed(() =>
  unstage.value ? "取消整文件暂存" : "暂存整文件",
);
const eligible = computed(() => {
  const { page, entry, expected } = props;
  return (
    page?.branch &&
    page.branch === expected &&
    entry &&
    !entry.submodule &&
    ["M", "D", "A", "R", "?"].includes(entry.status) &&
    (!entry.previous || unstage.value) &&
    !page.entries.some((e) => e.layer === "conflict")
  );
});
const partial = computed(() =>
  props.page?.entries.some(
    (e) =>
      e.layer !== props.entry?.layer &&
      (e.path === props.entry?.path ||
        e.previous === props.entry?.path ||
        e.path === props.entry?.previous),
  ),
);
watch([() => props.page?.version, () => props.entry?.key], () => {
  review.value = false;
});
async function submit() {
  const { page, entry, threadId, repository, host } = props;
  if (
    !page?.branch ||
    !entry ||
    !eligible.value ||
    props.disabled ||
    busy.value ||
    locked.value ||
    !review.value
  )
    return;
  review.value = false;
  const { branch, head, version } = page;
  await send((requestId) =>
    props.api.stage(host, {
      requestId,
      threadId,
      repository,
      branch,
      head,
      version,
      key: entry.key,
      unstage: unstage.value,
    }),
  );
}
</script>
<template>
  <section
    aria-label="文件暂存"
    v-if="entry || receipt || pending || error"
    :class="$style.box"
  >
    <p
      v-if="receipt"
      :role="
        ['unknown', 'rejected'].includes(receipt.state) ? 'alert' : 'status'
      "
    >
      最近一次暂存操作 · <bdi>{{ receipt.path }}</bdi> ·
      <strong>{{ receipt.detail }}</strong>
    </p>
    <p v-if="error" role="alert">{{ error }}</p>
    <template v-if="pending"
      ><p>
        正在核实原请求 <code>{{ pending }}</code
        >，请勿重复操作。
      </p>
      <button type="button" :disabled="busy" @click="read()">
        查询暂存结果
      </button>
      <button v-if="missing" type="button" :disabled="busy" @click="read(true)">
        仅在未受理时关闭原暂存请求
      </button></template
    >
    <template v-else-if="eligible && entry && !locked">
      <button
        type="button"
        v-if="!review"
        :disabled="disabled || busy"
        @click="review = true"
      >
        {{ action }}
      </button>
      <template v-else>
        <p>
          <strong>{{ action }}</strong> ·
          <bdi v-if="entry.previous">{{ entry.previous }} → </bdi
          ><bdi>{{ entry.path }}</bdi>
        </p>
        <p v-if="partial" role="alert">
          此路径同时有已暂存和未暂存的修改。原暂存内容将被替换，可能包含其他人的修改。
        </p>
        <p>
          {{
            unstage
              ? "将所列路径的暂存内容恢复到 HEAD。"
              : entry.status === "D"
                ? "将此文件的删除加入暂存区。"
                : "将当前整个文件写入暂存区，包括未显示的部分。"
          }}工作目录保持不变。模拟模式也会真实修改 Git 索引，不会提交或推送。
        </p>
        <button type="button" :disabled="disabled || busy" @click="submit">
          确认{{ action }}
        </button>
        <button type="button" @click="review = false">返回变更</button>
      </template>
    </template>
    <p v-else-if="entry && !eligible">
      当前变更无法在此暂存，请检查分支和冲突，或在终端处理。
    </p>
  </section>
</template>
<style module>
.box {
  margin: 12px 0;
  overflow-wrap: anywhere;
}
.box bdi {
  white-space: pre-wrap;
  font-family: monospace;
}
.box button {
  margin: 4px 10px 4px 0;
}
</style>
