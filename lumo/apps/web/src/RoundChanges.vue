<script setup lang="ts">
import type { ThreadView, Hello, client } from "@lumo/client-runtime";
import GitChanges from "./GitChanges.vue";
defineProps<{
  run: ThreadView["runs"][number];
  host: Hello;
  threadId: string;
  api: ReturnType<typeof client>;
}>();
const emit = defineEmits<{ expired: [] }>();
const status: Record<string, string> = {
  added: "新增",
  deleted: "删除",
  modified: "内容变化",
  mode: "可执行权限变化",
};
</script>
<template>
  <details v-for="r in run.rounds" :key="r.repository" :class="$style.round">
    <summary>
      本轮变更 · <bdi>{{ r.repository }}</bdi>
    </summary>
    <p v-if="!r.after && ['marked', 'running', 'stopping'].includes(run.phase)">
      任务尚未结算，结束后核对变更。
    </p>
    <p v-else-if="!r.before || !r.after">
      开始或结束记录不完整，无法核实本轮变更。
    </p>
    <template v-else>
      <p>记录覆盖两次采样之间的变化，无法确认由谁写入。</p>
      <p v-if="r.before.dirty && r.before.head !== r.after.head">
        开始时已有未提交改动，提交可能包含混合来源。
      </p>
      <strong>期间新增提交 · {{ r.commits?.length ?? "无法核实" }}</strong>
      <p v-if="!r.commits">
        请核对分支切换、历史改写或提交范围。最多列出 128 个提交。
      </p>
      <div v-for="oid in r.commits" :key="oid">
        <code>{{ oid }}</code>
      </div>
      <GitChanges
        v-if="r.commits?.length && host.capabilities.includes('git.history')"
        :key="threadId + run.id + r.repository"
        :thread-id="threadId"
        :host="host"
        :api="api"
        :repository="r.repository"
        :history="{ runId: run.id, before: r.before.head, after: r.after.head }"
        :files="[]"
        disabled
        @expired="emit('expired')"
      />
      <strong>文件净变化 · {{ r.netCount ?? "无法核实" }}</strong>
      <p v-if="!r.net">
        文件采样受限。仅比较可核实的普通文件，若既有未跟踪文件被新忽略规则隐藏，则标为采样受限。
      </p>
      <div v-for="file in r.net" :key="file.path">
        {{ status[file.status] }} · <bdi>{{ file.path }}</bdi>
      </div>
      <p v-if="r.net && Number(r.netCount) > r.net.length">
        仅展示前 {{ r.net.length }} 项。
      </p>
      <p v-if="r.before.index !== r.after.index">暂存区条目已变化。</p>
    </template>
    <template v-for="(point, i) in [r.before, r.after]" :key="i">
      <p v-if="point">
        {{ i ? "结束" : "开始" }} · {{ point.branch ?? "detached HEAD" }} ·
        {{ point.dirty ? "有未提交改动" : "Git 状态干净" }}<br /><code>{{
          point.head
        }}</code>
      </p>
    </template>
  </details>
</template>
<style module>
.round {
  overflow-wrap: anywhere;
  font-size: 14px;
  margin: 8px 0;
  white-space: normal;
}
.round p {
  margin: 6px 0;
  color: var(--dim);
}
.round strong {
  display: block;
  margin-top: 8px;
}
.round bdi {
  white-space: pre-wrap;
}
</style>
