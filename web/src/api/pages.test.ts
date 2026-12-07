import { describe, expect, it } from "vitest";
import { PREVIEW_LENGTH, previewOf } from "./pages";

describe("an embed's preview", () => {
  it("is the words of a page's markdown, without its block ids and syntax", () => {
    const markdown = [
      "<!-- block a -->",
      "# Plan",
      "",
      "<!-- block b -->",
      "> [!tip]+ Remember",
      "> Ship **on time**, with ==care== and a [link](https://example.com).",
      "  <!-- block c -->",
      "- [x] Done, ask @[Ada](user:0193a5b2-0000-7000-8000-0000000000c1)",
      "",
      "![[Roadmap]]{page:0193a5b2-0000-7000-8000-0000000000a1} and [[Note|a note]]",
      "",
      "Costs \\$5, not \\*bold\\*.",
    ].join("\n");
    expect(previewOf(markdown)).toBe(
      "Plan Remember Ship on time, with care and a link. Done, ask Ada Roadmap and Note " +
        "Costs $5, not *bold*.",
    );
  });

  it("is cut at a word, with an ellipsis, once it is long", () => {
    const preview = previewOf(`${"word ".repeat(100)}\n`);
    expect(preview.length).toBeLessThanOrEqual(PREVIEW_LENGTH + 1);
    expect(preview.endsWith("word…")).toBe(true);
  });

  it("is empty for an empty page", () => {
    expect(previewOf("<!-- block a -->\n")).toBe("");
  });
});
