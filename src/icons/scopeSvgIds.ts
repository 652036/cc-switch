/**
 * Namespace internal SVG `id` declarations and `#id` references (`url(#...)`,
 * `href="#..."`, `xlink:href="#..."`) so mounting multiple inline SVG icons
 * on the same page never produces duplicate DOM IDs.
 */
export function scopeSvgIds(svg: string, prefix: string): string {
  if (!svg || !prefix) return svg;
  const ids = new Set<string>();
  svg.replace(/\bid="([^"]+)"/g, (_, id: string) => {
    ids.add(id);
    return _;
  });
  if (ids.size === 0) return svg;

  let scoped = svg;
  for (const id of ids) {
    const nextId = `${prefix}-${id}`;
    const escaped = id.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    scoped = scoped
      .replace(new RegExp(`\\bid="${escaped}"`, "g"), `id="${nextId}"`)
      .replace(new RegExp(`url\\(#${escaped}\\)`, "g"), `url(#${nextId})`)
      .replace(
        new RegExp(`\\b(xlink:)?href="#${escaped}"`, "g"),
        (_, xlink: string | undefined) => `${xlink ?? ""}href="#${nextId}"`,
      );
  }
  return scoped;
}
