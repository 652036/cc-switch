/**
 * Render the complete MCP server object that the import path will persist.
 *
 * The value comes directly from JSON.parse, so serializing it again preserves
 * every field and JSON value while producing a readable, untruncated preview.
 */
export function formatMcpServerSpec(spec: unknown): string {
  return JSON.stringify(spec, null, 2) ?? "null";
}
