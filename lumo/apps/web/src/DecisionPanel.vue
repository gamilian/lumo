<script setup lang="ts">
import { ref } from "vue";
import type { RequestView, TaskAction } from "@lumo/client-runtime";
const props = defineProps<{
  request: RequestView;
  threadId: string;
  runId: string;
  target: string;
  disabled: boolean;
}>();
const emit = defineEmits<{ decide: [TaskAction] }>();
const answers = ref(props.request.questions.map(() => ""));
function respond(allow?: boolean) {
  const { threadId, runId, target, request } = props;
  const scope = { threadId, runId, target, key: request.key };
  emit(
    "decide",
    allow === undefined
      ? { ...scope, kind: "answer", answers: [...answers.value] }
      : { ...scope, kind: "approve", allow },
  );
}
</script>
<template>
  <div :class="$style.card">
    <h3>{{ request.title }}</h3>
    <pre v-if="request.detail">{{ request.detail }}</pre>
    <form v-if="request.questions.length" @submit.prevent="respond()">
      <label v-for="(q, i) in request.questions" :key="i"
        >{{ q.text }}
        <select v-if="!q.custom" v-model="answers[i]" required>
          <option value="" disabled>选择回答</option>
          <option v-for="option in q.options" :key="option">
            {{ option }}
          </option>
        </select>
        <template v-else
          ><input
            required
            :list="request.key + i"
            v-model="answers[i]" /><datalist :id="request.key + i">
            <option
              v-for="option in q.options"
              :key="option"
              :value="option"
            /></datalist
        ></template> </label
      ><button :disabled="disabled || answers.some((a) => !a.trim())">
        提交回答
      </button>
    </form>
    <template v-else
      ><button :disabled="disabled" @click="respond(true)">允许一次</button
      ><button :disabled="disabled" @click="respond(false)">
        拒绝
      </button></template
    >
  </div>
</template>
<style module>
.card {
  background: #f5f3ff;
  border-radius: 12px;
  padding: 16px;
  margin: 12px 0;
}
.card h3 {
  margin-top: 0;
}
.card button {
  margin: 8px 8px 0 0;
}
</style>
