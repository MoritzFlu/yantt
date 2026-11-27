import { HighlightStyle } from "@codemirror/language";
import { tags } from "@lezer/highlight";
import { markTag } from "./syntax";

/** Highlight style mapping lezer tags to theme roles (`--y-syn-*`); no colour literals. */
export const previewHighlight = HighlightStyle.define([
  { tag: [tags.heading, tags.heading1, tags.heading2, tags.heading3, tags.heading4, tags.heading5, tags.heading6], color: "var(--y-syn-heading)", fontWeight: "600" },
  { tag: tags.emphasis, color: "var(--y-syn-emphasis)", fontStyle: "italic" },
  { tag: tags.strong, color: "var(--y-syn-strong)", fontWeight: "700" },
  { tag: tags.strikethrough, textDecoration: "line-through" },
  { tag: tags.link, color: "var(--y-syn-link)", textDecoration: "underline" },
  { tag: tags.url, color: "var(--y-syn-url)" },
  { tag: tags.monospace, color: "var(--y-syn-code)", backgroundColor: "var(--y-syn-code-bg)" },
  { tag: markTag, backgroundColor: "var(--y-syn-mark-bg)" },
  { tag: tags.quote, color: "var(--y-syn-quote)" },
  { tag: tags.list, color: "var(--y-syn-list-marker)" },
  { tag: [tags.processingInstruction, tags.contentSeparator, tags.meta], color: "var(--y-syn-meta)" },
  { tag: [tags.keyword, tags.operatorKeyword, tags.modifier, tags.controlKeyword], color: "var(--y-syn-keyword)" },
  { tag: [tags.string, tags.special(tags.string), tags.regexp], color: "var(--y-syn-string)" },
  { tag: [tags.number, tags.bool, tags.null, tags.atom], color: "var(--y-syn-number)" },
  { tag: [tags.comment, tags.lineComment, tags.blockComment], color: "var(--y-syn-comment)", fontStyle: "italic" },
  { tag: [tags.typeName, tags.className, tags.namespace], color: "var(--y-syn-type)" },
  { tag: [tags.function(tags.variableName), tags.function(tags.propertyName), tags.macroName], color: "var(--y-syn-function)" },
  { tag: [tags.variableName, tags.propertyName, tags.definition(tags.variableName)], color: "var(--y-syn-variable)" },
]);
