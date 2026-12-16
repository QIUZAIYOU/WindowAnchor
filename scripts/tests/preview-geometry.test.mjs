import test from "node:test";
import assert from "node:assert/strict";
import { previewLabelOwners, previewMonitorRect } from "../../ui/geometry.js";

const bounds = (left, top, right, bottom) => ({ left, top, right, bottom });
const screen = bounds(3840, 0, 7680, 2160);
const ghost = (screenBounds, maximized, area) => ({ screenBounds, maximized, area });

test("preview maximized geometry is the full monitor bounds, not the taskbar work area", () => {
  const monitor = { bounds: screen, work: bounds(3840, 0, 7680, 2076) };
  assert.deepEqual(previewMonitorRect(monitor), { left: 3840, top: 0, width: 3840, height: 2160 });
  assert.equal(previewMonitorRect({ bounds: bounds(10, 0, 10, 100) }), null);
  assert.equal(previewMonitorRect({ bounds: bounds(0, 100, 100, 0) }), null);
  assert.equal(previewMonitorRect(null), null);
});

test("a lone rule on another screen keeps its label", () => {
  const windows = [ghost(screen, false, 500_000)];
  assert.deepEqual([...previewLabelOwners(windows, bounds(0, 0, 3840, 2160))], [0]);
});

test("a normal window in front of a maximized backdrop is the only label owner", () => {
  const windows = [ghost(screen, true, 8_294_400), ghost(screen, false, 450_000)];
  assert.deepEqual([...previewLabelOwners(windows, bounds(0, 0, 3840, 2160))], [1]);
});

test("overlapping normal windows on one screen share one label", () => {
  const windows = [ghost(screen, false, 500_000), ghost(screen, true, 8_294_400), ghost(screen, false, 250_000), ghost(screen, false, 250_000)];
  // The two equally small windows tie; the earlier rule keeps the label.
  assert.deepEqual([...previewLabelOwners(windows, bounds(0, 0, 3840, 2160))], [2]);
});

test("only maximized rules on a screen still produce one label", () => {
  const windows = [ghost(screen, true, 8_294_400), ghost(screen, true, 8_294_400)];
  assert.deepEqual([...previewLabelOwners(windows, bounds(0, 0, 3840, 2160))], [0]);
});

test("rules on the selected screen are silhouettes only", () => {
  const left = bounds(0, 0, 3840, 2160);
  const windows = [ghost(left, true, 8_000_000), ghost(left, false, 300_000), ghost(screen, false, 400_000), ghost(null, false, 100)];
  assert.deepEqual([...previewLabelOwners(windows, left)], [2]);
});

test("mirrored screens sharing one preview rectangle label only one rule", () => {
  const mirrored = ghost(bounds(3840, 0, 7680, 2160), false, 300_000);
  const windows = [ghost(screen, false, 500_000), mirrored, ghost({ ...screen }, true, 8_294_400)];
  assert.deepEqual([...previewLabelOwners(windows, bounds(0, 0, 3840, 2160))], [1]);
  assert.deepEqual([...previewLabelOwners(windows, screen)], []);
});

test("separate other screens each keep one label", () => {
  const third = bounds(7680, 0, 10240, 1080);
  const windows = [ghost(screen, false, 500_000), ghost(screen, false, 100_000), ghost(third, true, 2_764_800)];
  assert.deepEqual([...previewLabelOwners(windows, bounds(0, 0, 3840, 2160))], [1, 2]);
});
