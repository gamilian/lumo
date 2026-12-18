<script setup lang="ts">
import { computed } from "vue";
import type { ThreadView, DecisionEvidence } from "@lumo/client-runtime";
const props = defineProps<{ run: ThreadView["runs"][number] }>();
const commands = computed(
  () => new Map(props.run.commands?.map((c) => [c.tool, c])),
);
const labels: Record<string, string> = {
  completed: "已结束",
  failed: "执行失败",
  declined: "已拒绝",
  unconfirmed: "尚无结束记录",
};
const choices: Record<DecisionEvidence["decision"], string> = {
  allowed: "已允许一次",
  denied: "已拒绝",
  answered: "已回答",
  unrecorded: "未记录决定",
};
const delivery: Record<DecisionEvidence["delivery"], string> = {
  decided: "已保存决定",
  claimed: "准备投递",
  sending: "等待 Agent 确认",
  unconfirmed: "投递未确认，请核实",
  resolved: "Agent 已结束此请求",
  expired: "请求已失效",
  closed: "请求已关闭，未记录投递",
};
const tools = computed(() =>
  props.run.tools.map((text, i) => ({
    text,
    command: commands.value.get(String(i)),
  })),
);
</script>
<template>
  <section
    v-if="run.decisions?.length"
    :class="$style.evidence"
    aria-label="审批与回答记录"
  >
    <p v-for="entry in run.decisions" :key="entry.key">
      {{ entry.title }} · {{ choices[entry.decision] }} ·
      {{ delivery[entry.delivery] }}
    </p>
    <small>投递记录仅说明请求处理进度。请结合工具输出核实实际执行结果。</small>
  </section>
  <section
    v-if="run.commands"
    :class="$style.evidence"
    aria-label="本轮命令与测试记录"
  >
    <small v-if="run.commands.length"
      >本轮命令 ·
      {{ run.commands.length }}
      条。请结合命令、退出码和输出核对实际测试范围。</small
    >
    <small v-else>本轮暂无命令执行记录，无法核实测试结果。</small>
  </section>
  <details
    v-for="({ text, command }, index) in tools"
    :key="index"
    :class="$style.tool"
  >
    <summary v-if="command">
      命令 · {{ labels[command.status] ?? "状态待核实"
      }}<template v-if="command.exitCode != null">
        · 退出码 {{ command.exitCode }}</template
      ><template v-else-if="command.status !== 'declined'"> · 无退出码</template
      ><template v-if="command.durationMs != null">
        · {{ command.durationMs }} ms</template
      ><br /><code>{{ command.command || "未提供命令" }}</code>
    </summary>
    <summary v-else>{{ text.split("\n")[0] }}</summary>
    <small v-if="command">工作目录 · {{ command.cwd || "未提供" }}</small>
    <pre>{{ text }}</pre>
  </details>
</template>
<style module>
.evidence {
  margin: 8px 0;
  color: var(--dim);
}
.tool {
  overflow-wrap: anywhere;
  margin: 6px 0;
}
.tool code {
  color: var(--text);
  white-space: pre-wrap;
}
</style>
