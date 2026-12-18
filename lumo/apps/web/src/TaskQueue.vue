<script setup lang="ts">
import { computed, ref, watch } from "vue";
import FileReferences from "./FileReferences.vue";
import type {
  ThreadView,
  QueueItem,
  ProjectFile,
  QueueOperation,
  ItemRef,
} from "@lumo/client-runtime";
const props = defineProps<{
  thread: ThreadView;
  savedEdit?: ItemRef;
  disabled: boolean;
  idle: boolean;
  stoppable: boolean;
  canTake: boolean;
  draftFiles: ProjectFile[];
  uploadBlocked: boolean;
  withDiff: boolean;
  withAttachments: boolean;
  ready: boolean;
}>();
const emit = defineEmits<{ operate: [QueueOperation] }>();
const queue = computed(() => props.thread.queue);
const editing = ref<{
  item: ItemRef;
  prompt: string;
  boundary: string;
  files?: ProjectFile[];
}>();
function itemRef(item: QueueItem): ItemRef {
  return {
    id: item.id,
    version: item.version,
    queueVersion: queue.value.version,
  };
}
function replace(item: QueueItem) {
  const r = props.thread.runs.at(-1);
  if (r && props.stoppable)
    emit("operate", {
      kind: "stopAndStart",
      item: itemRef(item),
      run: { runId: r.id, target: r.target, version: props.thread.version },
    });
}
function save() {
  const v = editing.value;
  if (
    !v ||
    v.item.queueVersion !== queue.value.version ||
    v.boundary !== props.thread.boundary
  )
    return;
  emit("operate", {
    kind: "edit",
    item: v.item,
    prompt: v.prompt,
    ...(v.files
      ? {
          files: v.files,
          ...(props.withAttachments ? { withAttachments: true } : {}),
          ...(props.withDiff ? { withDiff: true } : {}),
        }
      : {}),
  });
}
watch(
  () => props.savedEdit,
  (saved) => {
    const v = editing.value;
    if (
      v &&
      saved?.id === v.item.id &&
      saved.queueVersion === v.item.queueVersion
    )
      editing.value = undefined;
  },
);
const stale = computed(
  () =>
    editing.value &&
    (editing.value.item.queueVersion !== queue.value.version ||
      editing.value.boundary !== props.thread.boundary),
);
</script>
<template>
  <div :class="$style.queue">
    <div :class="$style.line">
      <h2>等待队列 · {{ queue.items.filter((i) => !i.frozen).length }}</h2>
      <button
        type="button"
        v-if="queue.paused"
        :disabled="
          disabled ||
          !ready ||
          !!queue.pending ||
          (thread.runs.at(-1)?.repairOnly && !idle) ||
          thread.runs.at(-1)?.setupBusy ||
          thread.runs.at(-1)?.steers.some((s) => s.status === 'Unknown') ||
          ['unknown', 'stopping'].includes(thread.runs.at(-1)?.phase ?? '')
        "
        @click="
          emit('operate', { kind: 'release', queueVersion: queue.version })
        "
      >
        继续队列
      </button>
      <button
        type="button"
        v-else
        :disabled="disabled"
        @click="emit('operate', { kind: 'pause', queueVersion: queue.version })"
      >
        暂停队列
      </button>
    </div>
    <p v-if="queue.paused">
      已暂停 · {{ queue.paused }}。单独发送不放行其他项。
    </p>
    <p v-else-if="idle && queue.items.length">
      等待执行名额，可暂停或调整队列。
    </p>
    <div v-if="queue.pending" :class="$style.note">
      停止后待发送 · {{ queue.pending.prompt }}
      <FileReferences :files="queue.pending.files" />
      <button
        :disabled="disabled"
        @click="
          emit('operate', {
            kind: 'cancelPending',
            id: queue.pending.id,
            queueVersion: queue.version,
          })
        "
      >
        取消待发送
      </button>
    </div>
    <ol>
      <li v-for="(item, i) in queue.items" :key="item.id">
        <div :class="$style.text">{{ i + 1 }}. {{ item.prompt }}</div>
        <small v-if="item.objective">入队时目标 · {{ item.objective }}</small>
        <FileReferences :files="item.files" />
        <small v-if="item.frozen">{{
          queue.pending?.id === item.id
            ? "等待停止确认"
            : "已领取，等待交付确认"
        }}</small>
        <div v-else :class="$style.line">
          <button
            :disabled="disabled || !!editing"
            @click="
              editing = {
                item: itemRef(item),
                prompt: item.prompt,
                files: item.files ? [...item.files] : undefined,
                boundary: thread.boundary,
              }
            "
          >
            编辑
          </button>
          <button
            :disabled="disabled || !i || queue.items[i - 1]?.frozen"
            @click="
              emit('operate', {
                kind: 'move',
                item: itemRef(item),
                position: String(i - 1),
              })
            "
          >
            上移
          </button>
          <button
            :disabled="
              disabled ||
              i === queue.items.length - 1 ||
              queue.items[i + 1]?.frozen
            "
            @click="
              emit('operate', {
                kind: 'move',
                item: itemRef(item),
                position: String(i + 1),
              })
            "
          >
            下移
          </button>
          <button
            v-if="idle"
            :disabled="disabled || !ready"
            @click="emit('operate', { kind: 'startOne', item: itemRef(item) })"
          >
            单独发送
          </button>
          <button
            v-else-if="stoppable"
            :disabled="disabled || !ready"
            @click="replace(item)"
          >
            停止当前轮并发送
          </button>
          <button
            :disabled="disabled"
            @click="emit('operate', { kind: 'remove', item: itemRef(item) })"
          >
            移除
          </button>
        </div>
      </li>
    </ol>
    <form v-if="editing" @submit.prevent="save">
      <label
        >编辑等待项<textarea
          v-model="editing.prompt"
          :disabled="disabled"
          :required="!editing.files?.some((f) => f.attachment)"
        />
      </label>
      <FileReferences
        :files="editing.files"
        editable
        :disabled="disabled || stale"
        @remove="(i) => editing?.files?.splice(i, 1)"
      />
      <button
        type="button"
        v-if="draftFiles.some((f) => !f.attachment?.skill)"
        :disabled="disabled || stale || uploadBlocked"
        @click="
          editing.files = [
            ...(editing.files ?? []).filter((f) => f.attachment?.skill),
            ...draftFiles.filter((f) => !f.attachment?.skill),
          ]
        "
      >
        用草稿引用替换
      </button>
      <p v-if="stale" role="alert">队列已变化，请保留需要的文字后重新选择。</p>
      <div :class="$style.line">
        <button
          :disabled="
            disabled ||
            stale ||
            (!editing.prompt.trim() &&
              !editing.files?.some((f) => f.attachment))
          "
        >
          保存修改</button
        ><button type="button" @click="editing = undefined">取消编辑</button>
      </div>
    </form>
    <div v-for="draft in queue.drafts" :key="draft.id" :class="$style.note">
      未发送 · {{ draft.prompt }}
      <FileReferences :files="draft.files" />
      <button
        :disabled="disabled || !canTake"
        @click="
          emit('operate', {
            kind: 'take',
            id: draft.id,
            ...(draft.files?.length
              ? {
                  withFiles: true,
                  ...(withAttachments ? { withAttachments: true } : {}),
                  ...(withDiff ? { withDiff: true } : {}),
                }
              : {}),
            queueVersion: queue.version,
          })
        "
      >
        取回到空输入框
      </button>
    </div>
  </div>
</template>
<style module>
.queue {
  border-top: 1px solid var(--border);
  padding-top: 18px;
  margin-top: 20px;
}
.line {
  display: flex;
  gap: 6px;
  align-items: center;
  flex-wrap: wrap;
}
.line h2 {
  margin-right: auto;
}
.queue .line button {
  padding: 6px 10px;
  font-size: 13px;
}
.queue ol {
  padding: 0;
  margin: 0;
}
.text {
  white-space: pre-wrap;
  max-height: 150px;
  overflow: auto;
  margin-bottom: 8px;
}
.note {
  background: #f5f3ff;
  padding: 12px;
  margin-top: 10px;
  border-radius: 10px;
}
.note button {
  margin-top: 6px;
}
</style>
