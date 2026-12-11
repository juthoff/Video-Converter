import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

afterEach(cleanup);

// Animation frames run at once, so that tests need not wait for one. In a microtask, not
// synchronously: the caller must have the id before its callback runs.
const waiting = new Set<number>();
let asked = 0;
globalThis.requestAnimationFrame = (callback) => {
  asked += 1;
  const id = asked;
  waiting.add(id);
  queueMicrotask(() => {
    if (waiting.delete(id)) callback(performance.now());
  });
  return id;
};
globalThis.cancelAnimationFrame = (id) => {
  waiting.delete(id);
};
