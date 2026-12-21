import type { EditorView, NodeViewConstructor } from "prosemirror-view";

/**
 * Draws every block of the editor's document again, as ProseMirror does when its node views
 * change: each is given in a new function, which draws the same.
 *
 * BlockNote's own blocks drawn outside React read whether the editor takes input once, as
 * they are drawn: a to-do's checkbox is disabled when it did not, and an open toggle
 * without blocks under it has no button to add one. The editor turning editable, or
 * read-only, draws nothing again by itself, as their props did not change.
 */
export function redrawBlocks(view: EditorView) {
  if (view.isDestroyed) {
    return;
  }
  const nodeViews = Object.entries(view.props.nodeViews ?? {}).map(
    ([type, draw]): [string, NodeViewConstructor] => [type, (...args) => draw(...args)],
  );
  view.setProps({ nodeViews: Object.fromEntries(nodeViews) });
}
