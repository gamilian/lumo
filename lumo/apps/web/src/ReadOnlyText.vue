<script setup lang="ts">
import { onMounted, onBeforeUnmount, ref } from "vue";
import { EditorView, gutter, GutterMarker } from "@codemirror/view";
import { EditorState } from "@codemirror/state";
import type { GitChanges } from "@lumo/client-runtime";
const props = defineProps<{
  text: string;
  label?: string;
  blocks?: GitChanges["lines"];
  selectable?: boolean;
}>();
const emit = defineEmits<{ pick: [number] }>();
function lineLabel(row: number) {
  const blocks = props.blocks!;
  let low = 0,
    high = blocks.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (Number(blocks[mid]!.row) <= row) low = mid + 1;
    else high = mid;
  }
  const b = blocks[low - 1];
  if (!b) return "";
  const n = Number(b.start) + row - Number(b.row);
  return n <= Number(b.end) ? (b.old ? "−" : "+") + n : "";
}
// A marker owns its patch row even during a scroll or a font remeasure.
class LineMarker extends GutterMarker {
  constructor(
    readonly row: number,
    readonly label: string,
  ) {
    super();
  }
  eq(other: LineMarker) {
    return other.row === this.row && other.label === this.label;
  }
  toDOM() {
    if (!props.selectable) return document.createTextNode(this.label);
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = this.label;
    button.addEventListener("click", () => emit("pick", this.row));
    return button;
  }
}
const mount = ref<HTMLElement>();
let editor: EditorView | undefined;
onMounted(() => {
  const root = mount.value!.attachShadow({ mode: "open" });
  editor = new EditorView({
    parent: root,
    root,
    doc: props.blocks ? props.text.replaceAll("\r\n", "\n") : props.text,
    extensions: [
      ...(props.blocks?.length
        ? [
            EditorState.lineSeparator.of("\n"),
            gutter({
              class: "diff-lines",
              lineMarker(view, line) {
                const row = view.state.doc.lineAt(line.from).number;
                const label = lineLabel(row);
                return label ? new LineMarker(row, label) : null;
              },
            }),
          ]
        : []),
      EditorState.readOnly.of(true),
      EditorView.editable.of(false),
      EditorView.contentAttributes.of({
        tabindex: "0",
        role: "textbox",
        "aria-label": props.label ?? "只读文件内容",
        "aria-readonly": "true",
      }),
      EditorView.theme({
        "&": { maxHeight: "42vh", fontSize: "13px" },
        ".cm-scroller": { overflow: "auto" },
        ".cm-content": { padding: "10px 4px" },
        ".cm-line": { overflowWrap: "normal" },
        ".diff-lines button": {
          font: "inherit",
          padding: "0 4px",
          height: "100%",
          background: "transparent",
          border: "none",
          textAlign: "right",
          cursor: "pointer",
          color: "#4b46af",
          minWidth: "3em",
        },
      }),
    ],
  });
});
onBeforeUnmount(() => editor?.destroy());
</script>
<template><div ref="mount" :class="$style.preview" /></template>
<style module>
.preview {
  min-width: 0;
  max-width: 100%;
  overflow: hidden;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: #f8f9fc;
}
</style>
