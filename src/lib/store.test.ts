import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { Store, useStore, useStoreSelector } from "./store";

describe("Store", () => {
  it("notifies subscribers on change and not on an identical value", () => {
    const store = new Store(1);
    const listener = vi.fn();
    const unsubscribe = store.subscribe(listener);
    store.set(2);
    store.set(2);
    store.update((n) => n + 1);
    expect(listener).toHaveBeenCalledTimes(2);
    expect(store.get()).toBe(3);
    unsubscribe();
    store.set(4);
    expect(listener).toHaveBeenCalledTimes(2);
  });

  it("drives React components through useStore", () => {
    const store = new Store("a");
    const { result } = renderHook(() => useStore(store));
    expect(result.current).toBe("a");
    act(() => store.set("b"));
    expect(result.current).toBe("b");
  });

  it("re-renders a selector hook only when the selected slice changes", () => {
    const store = new Store({ count: 0, other: 0 });
    let renders = 0;
    const { result } = renderHook(() => {
      renders++;
      return useStoreSelector(store, (s) => s.count);
    });
    const initial = renders;
    act(() => store.update((s) => ({ ...s, other: 1 })));
    expect(renders).toBe(initial);
    act(() => store.update((s) => ({ ...s, count: 5 })));
    expect(result.current).toBe(5);
  });
});
