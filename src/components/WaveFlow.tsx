import { useState } from "react";
import { useMixerStore } from "../store/mixer";
import { SYSTEM_DEFAULT_OUTPUT } from "../types";
import { ChannelIcon } from "./ChannelIcon";
import { AppIcon } from "./AppList/AppIcon";
import "./WaveFlow.css";

const stages = ["Inputs", "WaveSink channels", "WaveSink mixes", "Hardware outputs"];
const rowHeight = 60;
const cardHeight = 48;

type FlowNode = {
  id: string;
  label: string;
  detail: string;
  icon: string | null;
  color?: string | null;
  appIcon?: string | null;
};
type Wire = { from: string; to: string; stage: number; silent: boolean };

/** Walk each direction separately so shared buses never pull in sibling routes. */
export function traceRoute(selected: string, wires: Wire[]) {
  const nodes = new Set([selected]);
  const edges = new Set<Wire>();
  for (const upstream of [false, true]) {
    const reached = new Set([selected]);
    for (let step = 0; step < stages.length - 1; step++) {
      const stage = upstream ? stages.length - 2 - step : step;
      for (const wire of wires) {
        if (wire.stage !== stage || !reached.has(upstream ? wire.to : wire.from)) continue;
        const next = upstream ? wire.from : wire.to;
        reached.add(next);
        nodes.add(next);
        edges.add(wire);
      }
    }
  }
  return { nodes, edges };
}

export function WaveFlow() {
  const routing = useMixerStore((s) => s.routing);
  const devices = useMixerStore((s) => s.inputDevices);
  const outputs = useMixerStore((s) => s.outputDevices);
  const streams = useMixerStore((s) => s.appStreams);
  const history = useMixerStore((s) => s.seenApps);
  const [selection, select] = useState<string | null>(null);
  const columns: Map<string, FlowNode>[] = stages.map(() => new Map());
  const [sources, channels, mixes, sinks] = columns;
  const wires: Wire[] = [];
  const connect = (stage: number, from: string, to: string, silent = false) => {
    if (!columns[stage].has(from) || !columns[stage + 1].has(to)) return;
    const existing = wires.find((w) => w.from === from && w.to === to);
    if (existing) existing.silent &&= silent;
    else wires.push({ stage, from, to, silent });
  };
  for (const input of routing?.inputs ?? []) {
    const id = "channel:" + input.id;
    channels.set(id, {
      id,
      label: input.label,
      icon: input.icon,
      color: input.icon_color,
      detail: input.muted
        ? "Muted"
        : input.kind === "hardware"
          ? "Hardware channel"
          : "App channel",
    });
  }
  for (const device of devices) {
    if (
      device.is_virtual &&
      !routing?.inputs.some((i) => i.kind === "hardware" && i.source_name === device.name)
    )
      continue;
    const id = "device:" + device.name;
    sources.set(id, {
      id,
      label: device.description || device.name,
      detail: device.is_virtual ? "Virtual input" : "Hardware input",
      icon: "mic",
    });
  }
  for (const input of routing?.inputs ?? []) {
    if (input.kind === "hardware") connect(0, "device:" + input.source_name, "channel:" + input.id);
  }
  const appId = (app: { match_prop: string; match_value: string }) =>
    "app:" + JSON.stringify([app.match_prop, app.match_value]);
  for (const stream of streams) {
    const id = appId(stream);
    sources.set(id, {
      id,
      label: stream.alias ?? stream.app_name,
      detail: "Application",
      icon: null,
      appIcon: stream.icon_path,
    });
    if (stream.assigned_sink)
      connect(
        0,
        id,
        "channel:" + stream.assigned_sink,
        stream.muted || stream.volume_percent === 0,
      );
  }
  for (const app of history) {
    const id = appId(app);
    if (app.ignored || sources.has(id)) continue;
    sources.set(id, {
      id,
      label: app.alias ?? app.display_name,
      detail: "Not running",
      icon: null,
      appIcon: app.icon_path,
    });
    if (app.assigned_sink) connect(0, id, "channel:" + app.assigned_sink, true);
  }
  const defaultDevice = outputs.find((o) => o.is_default);
  for (const output of outputs) {
    const id = "output:" + output.name;
    sinks.set(id, {
      id,
      label: output.description || output.name,
      detail: output.is_default ? "System default" : "Hardware output",
      icon: "headphones",
    });
  }
  for (const mix of routing?.mixes ?? []) {
    const id = "mix:" + mix.id;
    mixes.set(id, {
      id,
      label: mix.label,
      detail: mix.muted ? "Muted" : "Mix",
      icon: mix.icon ?? "broadcast",
      color: mix.icon_color ?? "purple",
    });
    for (const input of routing?.inputs ?? []) {
      const cell = routing?.routes[input.id]?.[mix.id];
      if (cell?.enabled)
        connect(
          1,
          "channel:" + input.id,
          id,
          input.muted || !input.volume_percent || cell.muted || !cell.send_percent,
        );
    }
    for (const binding of mix.output_bindings) {
      const name = binding.device === SYSTEM_DEFAULT_OUTPUT ? defaultDevice?.name : binding.device;
      if (binding.enabled && name)
        connect(2, id, "output:" + name, mix.muted || !mix.volume_percent);
    }
  }

  const rows = columns.map((column) => Array.from(column.values()));
  const positions = new Map(
    rows.flatMap((column) =>
      column.map((node, row) => [node.id, row * rowHeight + cardHeight / 2] as const),
    ),
  );
  const height = Math.max(1, ...rows.map((column) => column.length)) * rowHeight;
  const trace = selection && positions.has(selection) ? traceRoute(selection, wires) : null;

  return (
    <main
      className="content waveflow"
      onKeyDown={(e) => {
        if (e.key === "Escape") select(null);
      }}
    >
      <div className="screen-head">
        <h1>WaveFlow</h1>
        <div className="sub">Select a node to trace its audio route.</div>
        {trace && (
          <button type="button" className="flow-clear" onClick={() => select(null)}>
            Clear selection
          </button>
        )}
      </div>
      <div className="sr-only" role="status">
        {trace &&
          (trace.edges.size === 0
            ? "No connected routes."
            : Array.from(
                trace.edges,
                (wire) =>
                  `${columns[wire.stage].get(wire.from)?.label} to ${columns[wire.stage + 1].get(wire.to)?.label}`,
              ).join(". "))}
      </div>
      <div className="flow-scroll">
        <div className="flow-board">
          {stages.map((stage, i) => (
            <h2 key={stage} style={{ gridColumn: 2 * i + 1 }}>
              {stage}
            </h2>
          ))}
          {rows.map((column, i) => (
            <section key={stages[i]} aria-label={stages[i]} style={{ gridColumn: 2 * i + 1 }}>
              {column.length === 0 && <div className="flow-empty">None</div>}
              {column.map((node) => (
                <button
                  key={node.id}
                  type="button"
                  className="flow-node"
                  style={{ height: cardHeight, marginBottom: rowHeight - cardHeight }}
                  title={node.label}
                  aria-pressed={node.id === selection}
                  data-dim={!!trace && !trace.nodes.has(node.id)}
                  onClick={() => select(node.id === selection ? null : node.id)}
                >
                  <span className="flow-icon">
                    {node.appIcon !== undefined ? (
                      <AppIcon iconPath={node.appIcon} />
                    ) : (
                      <ChannelIcon id={node.icon} color={node.color} />
                    )}
                  </span>
                  <span className="flow-copy">
                    <strong>{node.label}</strong>
                    <small>{node.detail}</small>
                  </span>
                </button>
              ))}
            </section>
          ))}
          {stages.slice(0, -1).map((stage, i) => (
            <svg
              key={stage}
              aria-hidden="true"
              className={"flow-wires stage-" + i}
              style={{ gridColumn: 2 * i + 2, height }}
              viewBox={`0 0 100 ${height}`}
              preserveAspectRatio="none"
            >
              {wires
                .filter((w) => w.stage === i)
                .map((w) => {
                  const y = positions.get(w.from),
                    end = positions.get(w.to);
                  const d = `M0 ${y} C48 ${y} 52 ${end} 100 ${end}`;
                  const traced = trace?.edges.has(w);
                  return (
                    <g
                      key={JSON.stringify([w.from, w.to])}
                      className={traced ? "flow-highlight" : undefined}
                      opacity={trace && !traced ? 0.1 : traced ? 1 : 0.62}
                    >
                      {traced && (
                        <g strokeDasharray={w.silent ? "3 3" : undefined}>
                          <path
                            d={d}
                            strokeWidth="14"
                            strokeOpacity=".10"
                            vectorEffect="non-scaling-stroke"
                          />
                          <path
                            d={d}
                            strokeWidth="9"
                            strokeOpacity=".22"
                            vectorEffect="non-scaling-stroke"
                          />
                          <path
                            d={d}
                            strokeWidth="6"
                            strokeOpacity=".35"
                            vectorEffect="non-scaling-stroke"
                          />
                        </g>
                      )}
                      <path
                        d={d}
                        vectorEffect="non-scaling-stroke"
                        strokeDasharray={w.silent ? "3 3" : undefined}
                      />
                      {traced && !w.silent && (
                        // A round cap stays circular as the wire column stretches.
                        <g className="flow-pulse" strokeLinecap="round">
                          <animateMotion path={d} dur="1.5s" repeatCount="indefinite" />
                          <path
                            d="M0 0h0"
                            strokeWidth="26"
                            strokeOpacity=".10"
                            vectorEffect="non-scaling-stroke"
                          />
                          <path
                            d="M0 0h0"
                            strokeWidth="20"
                            strokeOpacity=".22"
                            vectorEffect="non-scaling-stroke"
                          />
                          <path
                            d="M0 0h0"
                            strokeWidth="16"
                            strokeOpacity=".35"
                            vectorEffect="non-scaling-stroke"
                          />
                          <path d="M0 0h0" strokeWidth="12" vectorEffect="non-scaling-stroke" />
                        </g>
                      )}
                    </g>
                  );
                })}
            </svg>
          ))}
        </div>
      </div>
    </main>
  );
}
