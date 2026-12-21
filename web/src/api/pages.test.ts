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

  it("reads a page of unpaired brackets, or of many lines, in little time", () => {
    for (const markdown of [
      "\\[".repeat(100_000),
      "[".repeat(200_000),
      "[[a|".repeat(50_000),
      `${"**\n".repeat(500_000)}At last`,
    ]) {
      const started = performance.now();
      const preview = previewOf(markdown);
      expect(performance.now() - started).toBeLessThan(100);
      expect(preview.length).toBeLessThanOrEqual(PREVIEW_LENGTH + 1);
    }
    expect(previewOf("[".repeat(200_000)).endsWith("…")).toBe(true);
    // Words only far down a page of lines without any are past what a preview reads.
    expect(previewOf(`${"**\n".repeat(1000)}At last`)).toBe("At last");
    expect(previewOf(`${"**\n".repeat(500_000)}At last`)).toBe("");
  });

  it("is empty for an empty page", () => {
    expect(previewOf("<!-- block a -->\n")).toBe("");
  });
});
