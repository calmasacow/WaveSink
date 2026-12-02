import { expect, it } from "vitest";
import { traceRoute } from "./WaveFlow";

it("traces both directions through a channel without crossing shared mixes or outputs", () => {
  const wire = (stage: number, from: string, to: string) => ({ stage, from, to, silent: false });
  const route = [
    wire(0, "browser", "music"),
    wire(1, "music", "personal"),
    wire(1, "music", "stream"),
    wire(2, "personal", "headphones"),
  ];
  const trace = traceRoute("music", [
    ...route,
    wire(1, "chat", "personal"),
    wire(2, "monitor", "headphones"),
  ]);
  expect(trace.edges).toEqual(new Set(route));
  expect(trace.nodes).toEqual(new Set(["browser", "music", "personal", "stream", "headphones"]));
});
