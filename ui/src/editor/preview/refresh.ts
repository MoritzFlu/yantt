import { StateEffect } from "@codemirror/state";

/** Dispatched to make the preview rebuild its decorations (e.g. after the note index changed). */
export const refreshPreview = StateEffect.define<null>();
