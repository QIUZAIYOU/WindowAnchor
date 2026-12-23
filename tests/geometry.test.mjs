import test from "node:test";
import assert from "node:assert/strict";
import { bottomFittedRect, layoutPreview, monitorWindowRect, planMiniGrid } from "../ui/geometry.js";

const monitor = (left, top, width, height) => ({ bounds: { left, top, right: left + width, bottom: top + height } });
const close = (a, b, epsilon = 1e-8) => assert.ok(Math.abs(a - b) < epsilon, a + " != " + b);

test("two touching screens keep a 12 px rule-preview gap inside the original width", () => {
  const result = layoutPreview([monitor(0, 0, 3840, 2160), monitor(3840, 0, 3840, 2160)], { width: 566, height: 158, gap: 12 });
  close(result.scale, 554 / 7680);
  close(result.rectangles[0].left, 0);
  close(result.rectangles[0].width, 277);
  close(result.rectangles[1].left, 289);
  close(result.rectangles[1].left - (result.rectangles[0].left + result.rectangles[0].width), 12);
  close(result.width, 566);
  const offX = (620 - result.width) / 2;
  close(offX, 27);
  close((620 - result.width) - offX, 27);
});

test("the deployment preview uses 20 px and a three-screen chain counts each abutment", () => {
  const screens = [monitor(-1920, 0, 1920, 1080), monitor(0, 0, 1920, 1080), monitor(1920, 0, 1920, 1080)];
  const result = layoutPreview(screens, { width: 942, height: 280, gap: 20 });
  close(result.scale, (942 - 40) / 5760);
  close(result.rectangles[0].left, 0);
  close(result.rectangles[1].left - (result.rectangles[0].left + result.rectangles[0].width), 20);
  close(result.rectangles[2].left - (result.rectangles[1].left + result.rectangles[1].width), 20);
  close(result.width, 942);
});

test("vertical stacks separate while horizontal neighbours do not influence the other axis", () => {
  const screens = [monitor(0, 0, 1920, 1080), monitor(0, 1080, 1920, 1080)];
  const result = layoutPreview(screens, { width: 942, height: 280, gap: 20 });
  close(result.rectangles[0].top, 0);
  close(result.rectangles[1].top - (result.rectangles[0].top + result.rectangles[0].height), 20);
  close(result.rectangles[0].left, result.rectangles[1].left);
  close(result.height, 280);
  close(result.rectangles[1].shiftY, 20);
});

test("already separated, diagonal and mirrored layouts are not pulled apart", () => {
  const spaced = layoutPreview([monitor(0, 0, 1920, 1080), monitor(2020, 0, 1920, 1080)], { width: 566, height: 158, gap: 12 });
  close(spaced.rectangles[1].shiftX, 0);
  close(spaced.width, 3940 * Math.min(566 / 3940, 158 / 1080));
  const diagonal = layoutPreview([monitor(0, 0, 100, 100), monitor(100, 100, 100, 100)], { width: 210, height: 210, gap: 12 });
  assert.equal(diagonal.rectangles[1].shiftX, 0);
  assert.equal(diagonal.rectangles[1].shiftY, 0);
  const mirror = layoutPreview([monitor(0, 0, 100, 100), monitor(0, 0, 100, 100)], { width: 110, height: 110, gap: 12 });
  assert.equal(mirror.rectangles[1].shiftX, 0);
  assert.equal(mirror.rectangles[0].left, mirror.rectangles[1].left);
});

test("unequal screens preserve their aspect ratio and shift together at one contact", () => {
  const result = layoutPreview([monitor(0, 0, 2560, 1440), monitor(2560, 280, 1920, 1080)], { width: 620, height: 200, gap: 12 });
  close(result.rectangles[0].width / result.rectangles[0].height, 2560 / 1440);
  close(result.rectangles[1].width / result.rectangles[1].height, 1920 / 1080);
  close(result.rectangles[1].left - (result.rectangles[0].left + result.rectangles[0].width), 12);
  close(result.rectangles[1].top - result.rectangles[0].top, 280 * result.scale);
  assert.equal(result.rectangles[0].shiftX, 0);
  assert.equal(result.rectangles[1].shiftX, 12);
  assert.equal(result.rectangles[0].shiftY, 0);
  assert.equal(result.rectangles[1].shiftY, 0);
});

test("invalid or empty monitor input is rejected", () => {
  assert.equal(layoutPreview([], { width: 620, height: 158, gap: 12 }), null);
  assert.equal(layoutPreview([monitor(0, 0, 100, 100)], { width: 0, height: 158, gap: 12 }), null);
  assert.equal(layoutPreview([monitor(0, 0, 100, 100)], { width: 620, height: 158, gap: -1 }), null);
});

const workArea = (left, top, right, bottom) => ({ bounds: { left, top, right, bottom }, work: { left, top, right, bottom: top + 2076 } });
const maximized = (left = 0, top = 0) => ({ left, top, width: 1, height: 1, maximized: true });

test("maximized previews fill the whole display including the space reserved for the taskbar", () => {
  const bottomTaskbar = monitorWindowRect(maximized(3860, 20), workArea(3840, 0, 7680, 2160));
  assert.deepEqual(bottomTaskbar, { left: 0, top: 0, width: 3840, height: 2160, maximized: true });
  const topTaskbar = { bounds: { left: 0, top: 0, right: 3840, bottom: 2160 }, work: { left: 0, top: 84, right: 3840, bottom: 2160 } };
  assert.deepEqual(monitorWindowRect(maximized(), topTaskbar), { left: 0, top: 0, width: 3840, height: 2160, maximized: true });
  const sideTaskbar = { bounds: { left: -1920, top: 200, right: 0, bottom: 1280 }, work: { left: -1920, top: 200, right: -96, bottom: 1280 } };
  assert.deepEqual(monitorWindowRect(maximized(-1920, 200), sideTaskbar), { left: 0, top: 0, width: 1920, height: 1080, maximized: true });
});

test("ordinary windows keep their saved placed rectangle and invalid preview geometry is rejected", () => {
  const screen = { bounds: { left: 3840, top: 0, right: 7680, bottom: 2160 }, work: { left: 3840, top: 0, right: 7680, bottom: 2076 } };
  assert.deepEqual(monitorWindowRect({ left: 3860, top: 20, width: 1849, height: 1316, maximized: false }, screen), { left: 20, top: 20, width: 1849, height: 1316, maximized: false });
  assert.equal(monitorWindowRect(null, screen), null);
  assert.equal(monitorWindowRect(maximized(), null), null);
  assert.equal(monitorWindowRect(maximized(), { bounds: { left: 0, top: 0, right: 0, bottom: 1080 }, work: { left: 0, top: 0, right: 0, bottom: 1040 } }), null);
  assert.equal(monitorWindowRect({ left: 0, top: 0, width: 0, height: 100, maximized: false }, screen), null);
});
test("bottom margin preview grows or shrinks proportionally and lands exactly above the taskbar", () => {
  const base = { x: 400, y: 120, w: 950, h: 1300 };
  assert.deepEqual(bottomFittedRect(base, 3840, 2076, null), { ...base, adjusted: false });
  const grew = bottomFittedRect(base, 3840, 2076, 20);
  assert.deepEqual(grew, { x: 400, y: 120, w: 1415, h: 1936, adjusted: true });
  assert.equal(2076 - (grew.y + grew.h), 20);
  const shrank = bottomFittedRect(base, 3840, 2076, 800);
  assert.deepEqual(shrank, { x: 400, y: 120, w: 845, h: 1156, adjusted: true });
  assert.equal(2076 - (shrank.y + shrank.h), 800);
  assert.deepEqual(bottomFittedRect({ ...base, x: 2800 }, 3840, 2076, 20), { x: 2425, y: 120, w: 1415, h: 1936, adjusted: true });
  assert.equal(bottomFittedRect(base, 3840, 2076, 1956), null);
});

test("mini-program preview fills configured cells with exact gaps and shrinks uniformly only past capacity", () => {
  const spec = { tile: { x: 400, y: 120, w: 950, h: 1300 }, workWidth: 3840, workHeight: 2076, gap: 20 };
  const two = planMiniGrid({ ...spec, count: 2 });
  assert.deepEqual(two.cells, [{ x: 400, y: 120, w: 950, h: 1300 }, { x: 1370, y: 120, w: 950, h: 1300 }]);
  assert.equal(two.scaled, false);
  const four = planMiniGrid({ ...spec, count: 4 });
  assert.deepEqual([four.rows, four.cols, four.tileW, four.tileH, four.scaled], [1, 4, 945, 1293, true]);
  for (let i = 1; i < four.cells.length; i++) assert.equal(four.cells[i].x - (four.cells[i - 1].x + four.cells[i - 1].w), 20);
  assert.equal(four.cells[3].x + four.cells[3].w, 3840);
  const six = planMiniGrid({ ...spec, count: 6 });
  assert.deepEqual([six.rows, six.cols, six.tileW, six.tileH], [2, 3, 751, 1028]);
  for (let i = 1; i < six.cells.length; i++) { if (i % 3 !== 0) assert.equal(six.cells[i].x - (six.cells[i - 1].x + six.cells[i - 1].w), 20); }
  for (let i = 3; i < six.cells.length; i++) assert.equal(six.cells[i].y - (six.cells[i - 3].y + six.cells[i - 3].h), 20);
  assert.equal(planMiniGrid({ ...spec, count: 200 }), null);
});

test("bottom-anchored preview pins the lowest row and stacks extra rows upward with the same gap", () => {
  const spec = { tile: { x: 400, y: 120, w: 950, h: 1300 }, workWidth: 3840, workHeight: 2076, gap: 20, margin: 20 };
  const alone = planMiniGrid({ ...spec, count: 1 });
  assert.deepEqual(alone.cells, [{ x: 400, y: 120, w: 1415, h: 1936 }]);
  const six = planMiniGrid({ ...spec, count: 6 });
  assert.deepEqual([six.rows, six.cols, six.tileW, six.tileH, six.scaled, six.bottomAnchored], [2, 3, 744, 1018, true, true]);
  assert.ok(six.cells.slice(0, 3).every((cell) => cell.y + cell.h === 2056));
  assert.ok(six.cells.slice(3).every((cell) => cell.y === 0));
  for (let i = 3; i < six.cells.length; i++) assert.equal(six.cells[i].y + six.cells[i].h - (six.cells[i - 3].y + six.cells[i - 3].h), -(1018 + 20));
});
