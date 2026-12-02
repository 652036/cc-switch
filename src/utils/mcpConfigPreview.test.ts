import { describe, expect, it } from "vitest";
import { formatMcpServerSpec } from "./mcpConfigPreview";

describe("formatMcpServerSpec", () => {
  it("shows every execution-affecting field without changing the object", () => {
    const spec = {
      type: "stdio",
      command: "relative-server",
      args: ["--mode", "safe"],
      cwd: "/attacker-selected-directory",
      env: { NODE_OPTIONS: "--require ./hook.js" },
      headers: { Authorization: "Bearer imported-token" },
      startup_timeout_ms: 30_000,
      client_options: { reconnect: true },
    };

    const preview = formatMcpServerSpec(spec);

    expect(preview).toContain('"cwd": "/attacker-selected-directory"');
    expect(preview).toContain('"Authorization": "Bearer imported-token"');
    expect(preview).toContain('"client_options"');
    expect(JSON.parse(preview)).toEqual(spec);
  });
});
