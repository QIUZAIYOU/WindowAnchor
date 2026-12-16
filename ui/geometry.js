/**
 * Return a relative origin that centers a visible rectangle in its work area.
 * The caller supplies already validated integer dimensions that fit the area.
 */
export function centeredOrigin(workWidth, workHeight, width, height) {
  const values = [workWidth, workHeight, width, height];
  if (!values.every(Number.isSafeInteger) || workWidth <= 0 || workHeight <= 0 || width <= 0 || height <= 0 || width > workWidth || height > workHeight) return null;
  return { x: Math.floor((workWidth - width) / 2), y: Math.floor((workHeight - height) / 2) };
}
