import { BlockNoteSchema } from "@blocknote/core";
import { calloutBlock } from "./callout-block";
import {
  calloutBlockConfig,
  databaseBlockConfig,
  embedBlockConfig,
  mentionInlineConfig,
} from "./custom-blocks";
import { databaseBlock } from "./database-block";
import { embedBlock } from "./embed-block";
import { mentionInline } from "./mention";

/**
 * The page editor's schema: BlockNote's default blocks and inline content and
 * the app's own, each under its type's name. tools/blocknote-fixtures makes
 * the same schema from the configs in custom-blocks.ts.
 */
export const schema = BlockNoteSchema.create().extend({
  blockSpecs: {
    [databaseBlockConfig.type]: databaseBlock(),
    [calloutBlockConfig.type]: calloutBlock(),
    [embedBlockConfig.type]: embedBlock(),
  },
  inlineContentSpecs: { [mentionInlineConfig.type]: mentionInline },
});
