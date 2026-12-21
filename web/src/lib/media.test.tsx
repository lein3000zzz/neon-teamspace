import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { mockColorScheme } from "@/test/color-scheme";
import { DARK_QUERY } from "@/theme/preferences";
import { useMediaQuery } from "./media";

describe("useMediaQuery", () => {
  it("follows the query as it starts and stops matching", () => {
    const scheme = mockColorScheme("light");
    const { result } = renderHook(() => useMediaQuery(DARK_QUERY));
    expect(result.current).toBe(false);

    act(() => scheme.set("dark"));
    expect(result.current).toBe(true);

    act(() => scheme.set("light"));
    expect(result.current).toBe(false);
  });

  it("matches nothing where matchMedia does not exist", () => {
    // The setup stubs one for every test, and jsdom has its own.
    vi.stubGlobal("matchMedia", undefined);
    const { result, unmount } = renderHook(() => useMediaQuery(DARK_QUERY));

    expect(result.current).toBe(false);
    unmount();
  });
});
