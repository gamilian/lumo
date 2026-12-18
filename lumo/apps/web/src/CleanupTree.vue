<script setup lang="ts">
import { ref, watch } from "vue";
import {
  type Hello,
  type client,
  type TreeEntry,
  type CleanupReceipt,
} from "@lumo/client-runtime";
import { useGitReceipt } from "./useGitReceipt";
const props = defineProps<{
  api: ReturnType<typeof client>;
  host: Hello;
  tree: TreeEntry;
  threadId: string;
  repository: string;
  opened: boolean;
  disabled: boolean;
}>();
const emit = defineEmits<{ expired: []; refresh: []; locked: [boolean] }>();
const review = ref(false),
  stopped = ref(false);
const { pending, receipt, error, missing, locked, busy, read, send } =
  useGitReceipt<CleanupReceipt>("cleanup", props, emit, (host, id, repo, key) =>
    props.api.readCleanup(
      host,
      id,
      repo,
      key ?? props.tree.lastRequest ?? undefined,
    ),
  );
function cancel() {
  review.value = false;
  stopped.value = false;
}
watch([() => props.tree, () => props.opened, () => props.disabled], cancel);
async function submit() {
  const tree = props.tree;
  if (!tree.confirmation || !stopped.value || !review.value || props.disabled)
    return;
  cancel();
  await send((id) => props.api.cleanup(props.host, tree, id));
}
</script>
<template>
  <article :class="$style.tree">
    <strong
      >{{ tree.branch }} ·
      {{
        tree.state === "removed"
          ? "已清理"
          : Number(tree.bytes).toLocaleString() + " 字节"
      }}</strong
    >
    <p>
      项目 <bdi>{{ tree.project }}</bdi
      ><br />仓库 <bdi>{{ repository }}</bdi
      ><br />目录 <bdi>{{ tree.path }}</bdi>
    </p>
    <p v-if="tree.actualBranch && tree.actualBranch !== tree.branch">
      当前分支 {{ tree.actualBranch }}
    </p>
    <p>
      检出版本 {{ tree.generation ?? "首次检出" }}<br />
      提交 <code>{{ tree.head || "无法核实" }}</code>
    </p>
    <p v-for="user in tree.users" :key="user.threadId">
      对话 {{ user.threadId }} · {{ user.settled ? "已结项" : "未结项" }} ·
      {{ user.blocked ? "有未结束的工作 · " : "" }}最近活动
      {{ new Date(Number(user.lastActivity)).toLocaleString() }}
    </p>
    <details v-if="tree.changes.length">
      <summary>未提交或额外文件 · {{ tree.changes.length }}</summary>
      <pre>{{ tree.changes.join("\n") }}</pre>
    </details>
    <details v-if="tree.ignored.length">
      <summary>忽略项 · {{ tree.ignored.length }}</summary>
      <pre>{{ tree.ignored.join("\n") }}</pre>
    </details>
    <p v-if="tree.state === 'removed'">
      续聊时核实原任务分支和提交，再重建工作树。
    </p>
    <p v-else-if="tree.blockers.length">{{ tree.blockers.join("。") }}</p>
    <p v-if="receipt" role="status">
      清理请求 {{ receipt.requestId }} · {{ receipt.detail }}
    </p>
    <p v-if="error" role="alert">{{ error }}</p>
    <template v-if="pending"
      ><button :disabled="busy" @click="read()">查询清理回执</button
      ><button v-if="missing" :disabled="busy" @click="read(true)">
        关闭未受理的清理请求
      </button></template
    >
    <template v-else-if="tree.confirmation && !locked">
      <button
        v-if="!review"
        :disabled="busy || disabled"
        @click="review = true"
      >
        预览清理
      </button>
      <div v-else>
        <p>
          将从主机移除 <bdi>{{ tree.path }}</bdi
          >，影响以上 {{ tree.users.length }} 条对话。保留任务分支
          {{ tree.branch }}、提交
          {{ tree.head }}
          和对话历史。本次没有忽略项。未提交内容无法通过分支恢复。
        </p>
        <label
          ><input
            type="checkbox"
            v-model="stopped"
          />我已核对目录并停止外部写入</label
        >
        <button @click="cancel">取消清理</button
        ><button :disabled="!stopped || disabled || busy" @click="submit">
          确认移除工作树
        </button>
      </div></template
    >
  </article>
</template>
<style module>
.tree {
  padding: 12px 0;
  border-top: 1px solid var(--dim);
  margin-top: 12px;
  overflow-wrap: anywhere;
}
.tree p {
  margin: 6px 0;
}
.tree pre {
  white-space: pre-wrap;
  max-height: 12em;
  overflow: auto;
}
.tree label {
  display: block;
  margin: 8px 0;
}
</style>
