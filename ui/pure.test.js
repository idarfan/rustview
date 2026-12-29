"use strict";
/* 前端純函式測試：node ui/pure.test.js（node:test，無需安裝套件） */
const { test } = require("node:test");
const assert = require("node:assert/strict");
const {
  bandFillSegments, rangeInfo, rangePosition, sanitizeGridPair,
  dropdownPosition, ensurePngFilename, capSubpaneHeights,
  visibleRangeFor, isRangeSane, axisWidthForLabels,
  axisWidthFromMeasured, logoRetryDelayMs, edgeScrollDelta, replayRangeFor,
  drawingVisibleInReplay, leftScaleVisible,
} = require("./pure.js");
const Pure = require("./pure.js");

const pt = (upper, lower, x = 0) => ({ upper, lower, x });

test("bandFillSegments：正常連續段", () => {
  assert.equal(bandFillSegments([pt(3, 1), pt(4, 2), pt(5, 3)]).length, 1);
  assert.equal(bandFillSegments([pt(3, 1), pt(4, 2)])[0].length, 2);
});

test("bandFillSegments：null/undefined 斷段，單點段丟棄", () => {
  const segs = bandFillSegments([pt(3, 1), pt(null, 1), pt(4, 2), pt(5, 3), pt(6, undefined), pt(7, 5)]);
  assert.equal(segs.length, 1);
  assert.equal(segs[0].length, 2);
});

test("bandFillSegments：NaN/Infinity 斷段", () => {
  const segs = bandFillSegments([
    pt(3, 1), pt(4, 2), pt(NaN, 2), pt(5, 3), pt(6, 4),
    pt(Infinity, 4), pt(7, 5), pt(8, -Infinity), pt(9, 7), pt(10, 8),
  ]);
  assert.deepEqual(segs.map((s) => s.length), [2, 2, 2]);
});

test("bandFillSegments：upper<lower 異常斷段、空輸入", () => {
  assert.deepEqual(bandFillSegments([pt(1, 3), pt(4, 2), pt(5, 3)]).map((s) => s.length), [2]);
  assert.deepEqual(bandFillSegments([]), []);
  assert.deepEqual(bandFillSegments(null), []);
  assert.deepEqual(bandFillSegments([pt(3, 1)]), []);
});

test("rangePosition：區間內與端點", () => {
  assert.equal(rangePosition(15, 10, 20), 50);
  assert.equal(rangePosition(10, 10, 20), 0);
  assert.equal(rangePosition(20, 10, 20), 100);
  assert.equal(rangePosition(10, 10, 10), 50);
});

test("rangePosition：NaN/Infinity/缺值回 null", () => {
  assert.equal(rangePosition(NaN, 10, 20), null);
  assert.equal(rangePosition(15, NaN, 20), null);
  assert.equal(rangePosition(15, 10, NaN), null);
  assert.equal(rangePosition(Infinity, 10, 20), null);
  assert.equal(rangePosition(15, -Infinity, 20), null);
  assert.equal(rangePosition(15, 10, Infinity), null);
  assert.equal(rangePosition(null, 10, 20), null);
  assert.equal(rangePosition(15, undefined, 20), null);
});

test("rangePosition：high<low 無效回 null", () => {
  assert.equal(rangePosition(15, 20, 10), null);
  assert.equal(rangeInfo(15, 20, 10).valid, false);
});

test("rangeInfo：超出區間夾值並標示方向", () => {
  const above = rangeInfo(25, 10, 20);
  assert.deepEqual([above.valid, above.pct, above.rawPct, above.outside], [true, 100, 150, "above"]);
  const below = rangeInfo(5, 10, 20);
  assert.deepEqual([below.valid, below.pct, below.rawPct, below.outside], [true, 0, -50, "below"]);
  assert.equal(rangeInfo(15, 10, 20).outside, null);
  assert.equal(rangeInfo(11, 10, 10).outside, "above");
  assert.equal(rangeInfo(11, 10, 10).pct, 100);
  assert.equal(rangeInfo(9, 10, 10).pct, 0);
});

test("sanitizeGridPair：比例夾 0.2-0.8", () => {
  assert.deepEqual(sanitizeGridPair([1, 1]), [0.5, 0.5]);
  assert.deepEqual(sanitizeGridPair([10, 1]), [0.8, 0.2]);
  assert.deepEqual(sanitizeGridPair([1, 10]).map((x) => Math.round(x * 10) / 10), [0.2, 0.8]);
  assert.deepEqual(sanitizeGridPair([0, 1]), [1, 1]);
  assert.deepEqual(sanitizeGridPair([NaN, 1]), [1, 1]);
  assert.deepEqual(sanitizeGridPair("x"), [1, 1]);
});


test("dropdownPosition：下方放得下往下開、left 夾視窗", () => {
  const p = dropdownPosition({
    anchor: { left: 900, top: 100, bottom: 130 }, viewportW: 1000, viewportH: 800,
    width: 320, height: 300,
  });
  assert.equal(p.openUp, false);
  assert.equal(p.left, 672);
  assert.equal(p.top, 134);
});

test("dropdownPosition：下方不足向上開，maxHeight 不超可用空間", () => {
  const p = dropdownPosition({
    anchor: { left: 100, top: 650, bottom: 680 }, viewportW: 1000, viewportH: 800,
    width: 320, height: 300,
  });
  assert.equal(p.openUp, true);
  assert.ok(p.top >= 8 && p.top + Math.min(300, p.maxHeight) <= 650);
  const narrow = dropdownPosition({
    anchor: { left: 300, top: 10, bottom: 40 }, viewportW: 360, viewportH: 300,
    width: 340, height: 340,
  });
  assert.ok(narrow.left + narrow.width <= 352);
  assert.ok(narrow.maxHeight <= 252);
});

test("ensurePngFilename：強制 .png", () => {
  assert.equal(ensurePngFilename("AXP-30m-20261223.png"), "AXP-30m-20261223.png");
  assert.equal(ensurePngFilename("shot.jpg"), "shot.png");
  assert.equal(ensurePngFilename("shot.PNG"), "shot.png");
  assert.equal(ensurePngFilename("noext"), "noext.png");
  assert.equal(ensurePngFilename("../../etc/passwd"), "passwd.png");
  assert.equal(ensurePngFilename(""), "rustview-screenshot.png");
  assert.equal(ensurePngFilename(null), "rustview-screenshot.png");
});

test("capSubpaneHeights：副圖總高不壓掉主圖最小高", () => {
  assert.deepEqual(capSubpaneHeights([70, 92], 800, 28, 140), [70, 92]);
  const capped = capSubpaneHeights([260, 260], 500, 28, 140);
  assert.ok(capped.reduce((s, h) => s + h, 0) <= 500 - 28 - 140 + 1);
  assert.ok(capped.every((h) => h >= 40));
});

test("visibleRangeFor：最近 140 根 + 右側 4 根邊距", () => {
  assert.deepEqual(visibleRangeFor(269), { from: 129, to: 272 });
  assert.deepEqual(visibleRangeFor(1254), { from: 1114, to: 1257 });
  assert.deepEqual(visibleRangeFor(50), { from: -2, to: 53 });
  assert.equal(visibleRangeFor(0), null);
});

test("isRangeSane：殘留未來空白範圍不合理、正常縮放保留", () => {
  // 舊 prepost 630 根範圍套到 269 根資料：右側大片空白 -> refit
  assert.equal(isRangeSane({ from: 486, to: 633 }, 269), false);
  assert.equal(isRangeSane({ from: 0, to: 1000 }, 269), false);
  assert.equal(isRangeSane({ from: -100, to: 100 }, 269), false);
  assert.equal(isRangeSane({ from: 260, to: 263 }, 269), false, "寬度過小");
  assert.equal(isRangeSane(null, 269), false);
  assert.equal(isRangeSane({ from: NaN, to: 10 }, 269), false);
  // 正常：fit 範圍、使用者縮放看全部、貼右緣
  assert.equal(isRangeSane({ from: 129, to: 272 }, 269), true);
  assert.equal(isRangeSane({ from: -2, to: 272 }, 269), true);
  assert.equal(isRangeSane({ from: 200, to: 260 }, 269), true);
});

test("axisWidthForLabels：依最長標籤估寬夾 72-180", () => {
  assert.equal(axisWidthForLabels(["137.85", "100.00M"]), 72);
  assert.equal(axisWidthForLabels(["1,234.56", "10.09M"]), 74);
  assert.equal(axisWidthForLabels(["123456.78"]), 82);
  assert.equal(axisWidthForLabels([]), 72);
  assert.equal(axisWidthForLabels(["x".repeat(30)]), 180);
});

test("bandFillSegments：x NaN/Infinity/缺失斷段（v0.1.4）", () => {
  const segs = bandFillSegments([
    pt(3, 1, 0), pt(4, 2, 10), pt(5, 3, NaN), pt(6, 4, 30), pt(7, 5, 40),
    pt(8, 6, Infinity), pt(9, 7, 60), pt(10, 8, 70),
    { upper: 11, lower: 9 }, pt(12, 10, 90), pt(13, 11, 100),
  ]);
  assert.deepEqual(segs.map((x) => x.length), [2, 2, 2, 2]);
  assert.ok(segs.flat().every((x) => Number.isFinite(x.x)));
});

test("axisWidthFromMeasured：取量測最大值統一、不小於下限", () => {
  assert.equal(axisWidthFromMeasured([72, 96.2, 80], 72), 97);
  assert.equal(axisWidthFromMeasured([60], 84), 84);
  assert.equal(axisWidthFromMeasured([], 72), 72);
  assert.equal(axisWidthFromMeasured([NaN, null, "x"], 72), 72);
  assert.equal(axisWidthFromMeasured([999], 72), 220);
});

test("logoRetryDelayMs：退避 5s 起上限 300s", () => {
  assert.deepEqual([0, 1, 2, 3, 4, 5, 99].map(logoRetryDelayMs),
    [5000, 15000, 30000, 60000, 120000, 300000, 300000]);
  assert.equal(logoRetryDelayMs(-1), 5000);
  assert.equal(logoRetryDelayMs(NaN), 5000);
});

test("edgeScrollDelta：邊緣捲動方向與速度", () => {
  assert.equal(edgeScrollDelta(500, 100, 900), 0);
  assert.ok(edgeScrollDelta(110, 100, 900) < 0);
  assert.ok(edgeScrollDelta(890, 100, 900) > 0);
  assert.equal(edgeScrollDelta(100, 100, 900), -18);
  assert.equal(edgeScrollDelta(900, 100, 900), 18);
  assert.equal(edgeScrollDelta(NaN, 100, 900), 0);
});

test("replayRangeFor：保留縮放寬度、右緣錨定回放點", () => {
  assert.deepEqual(replayRangeFor({ from: 100, to: 160 }, 200, 269), { from: 144, to: 204 });
  assert.deepEqual(replayRangeFor(null, 200, 269), { from: 60, to: 204 });
  assert.deepEqual(replayRangeFor({ from: 0, to: 1000 }, 50, 269), { from: 54 - 277, to: 54 });
});

test("回放早期範圍：from 遠小於 -30 放寬後 sane、步進/回退保留寬度", () => {
  const total = 269;
  const opts = { minFrom: 4 - Math.max(144, total + 8), maxWidth: Math.max(144, total + 8) };
  const early = replayRangeFor({ from: 100, to: 244 }, 10, total); // 手動寬 144
  assert.deepEqual(early, { from: -130, to: 14 });
  assert.equal(isRangeSane(early, total), false, "一般 keepRange 守衛仍擋過負左緣");
  assert.equal(isRangeSane(early, total, opts), true, "回放放寬後不被 fit 重置");
  for (const idx of [9, 11, 20]) { // 回退/步進寬度不變、右緣跟隨
    const r = replayRangeFor(early, idx, total);
    assert.equal(r.to - r.from, 144);
    assert.equal(r.to, idx + 4);
    assert.equal(isRangeSane(r, total, opts), true);
  }
  // 資料少於 140 根：fit 寬 144 在早期回放仍 sane
  const small = replayRangeFor(null, 10, 50);
  assert.deepEqual(small, { from: -130, to: 14 });
  assert.equal(isRangeSane(small, 50,
    { minFrom: 4 - Math.max(144, 50 + 8), maxWidth: Math.max(144, 50 + 8) }), true);
  // 放寬不放行殘留未來空白/過寬
  assert.equal(isRangeSane({ from: 486, to: 633 }, total, opts), false);
  assert.equal(isRangeSane({ from: -500, to: 14 }, total, opts), false);
});

test("drawingVisibleInReplay：未來點整條隱藏", () => {
  assert.equal(drawingVisibleInReplay([{ time: 10 }, { time: 20 }], 20), true);
  assert.equal(drawingVisibleInReplay([{ time: 10 }, { time: 21 }], 20), false);
  assert.equal(drawingVisibleInReplay([], 20), false);
  assert.equal(drawingVisibleInReplay([{ time: NaN }], 20), false);
});


test("leftScaleVisible：僅主圖格比較線", () => {
  assert.equal(leftScaleVisible("QQQ", 0, true), true);
  assert.equal(leftScaleVisible("QQQ", 1, true), false);
  assert.equal(leftScaleVisible(null, 0, true), false);
  assert.equal(leftScaleVisible("QQQ", 0, false), false);
});

/* v0.1.6 Watchlist 書籤/重排/格式/排序循環 */
test("nextBookmark cycles none-red-blue-green-yellow-purple-none", () => {
  assert.equal(Pure.nextBookmark(null), "red");
  assert.equal(Pure.nextBookmark("red"), "blue");
  assert.equal(Pure.nextBookmark("blue"), "green");
  assert.equal(Pure.nextBookmark("green"), "yellow");
  assert.equal(Pure.nextBookmark("yellow"), "purple");
  assert.equal(Pure.nextBookmark("purple"), null);
  assert.equal(Pure.nextBookmark("bogus"), "red");
});
test("moveVisible drag reorder before/after", () => {
  const v = ["A", "B", "C", "D"];
  assert.deepEqual(Pure.moveVisible(v, 0, 2, false), ["B", "C", "A", "D"]);
  assert.deepEqual(Pure.moveVisible(v, 3, 0, true), ["D", "A", "B", "C"]);
  assert.deepEqual(Pure.moveVisible(v, 1, 1, true), v);
  assert.deepEqual(Pure.moveVisible(v, 9, 0, true), v);
});
test("reorderVisible keeps hidden positions in filter", () => {
  const full = ["A", "X", "B", "Y", "C"];
  assert.deepEqual(Pure.reorderVisible(full, ["C", "A", "B"]), ["C", "X", "A", "Y", "B"]);
  assert.deepEqual(Pure.reorderVisible(full, ["A", "B", "C"]), full);
});
test("compactVolume matches screenshot format", () => {
  assert.equal(Pure.compactVolume(9380000), "9.38M");
  assert.equal(Pure.compactVolume(64620), "64.62K");
  assert.equal(Pure.compactVolume(6800000000), "6.8B");
  assert.equal(Pure.compactVolume(2430), "2.43K");
  assert.equal(Pure.compactVolume(999), "999");
  assert.equal(Pure.compactVolume(null), "未填寫");
});
test("nextSortState manual-asc-desc-manual", () => {
  assert.deepEqual(Pure.nextSortState({ sortKey: null, sortAsc: true }, "price"),
    { sortKey: "price", sortAsc: true });
  assert.deepEqual(Pure.nextSortState({ sortKey: "price", sortAsc: true }, "price"),
    { sortKey: "price", sortAsc: false });
  assert.deepEqual(Pure.nextSortState({ sortKey: "price", sortAsc: false }, "price"),
    { sortKey: null, sortAsc: true });
  assert.deepEqual(Pure.nextSortState({ sortKey: "price", sortAsc: false }, "volume"),
    { sortKey: "volume", sortAsc: true });
});

/* v0.1.6 主圖 amendment：時段判定/區間映射/格式殘餘 */
test("marketSession overnight/pre/regular/post/closed", () => {
  const ms = Pure.marketSession;
  assert.equal(ms({ weekday: 2, minutes: 150 }).kind, "overnight"); // 週二 02:30
  assert.equal(ms({ weekday: 2, minutes: 150 }).short, "Overnight");
  assert.equal(ms({ weekday: 1, minutes: 480 }).kind, "pre");
  assert.equal(ms({ weekday: 3, minutes: 600 }).kind, "regular");
  assert.equal(ms({ weekday: 3, minutes: 600 }).short, "RTH");
  assert.equal(ms({ weekday: 3, minutes: 1020 }).kind, "post");
  assert.equal(ms({ weekday: 3, minutes: 1230 }).kind, "overnight");
  assert.equal(ms({ weekday: 5, minutes: 1230 }).kind, "closed"); // 週五晚
  assert.equal(ms({ weekday: 6, minutes: 600 }).kind, "closed"); // 週六
  assert.equal(ms({ weekday: 0, minutes: 600 }).kind, "closed"); // 週日白天
  assert.equal(ms({ weekday: 0, minutes: 1230 }).kind, "overnight"); // 週日晚
  assert.equal(ms({ weekday: 1, minutes: 150 }).kind, "overnight"); // 週一凌晨
  assert.equal(ms({ weekday: 4, minutes: 600, holiday: true }).kind, "closed");
  assert.equal(ms({ weekday: 5, minutes: 800, earlyClose: true }).kind, "post"); // 提早收盤後
  assert.equal(ms({ weekday: 5, minutes: 700, earlyClose: true }).kind, "regular");
});
test("utcOffsetLabel DST", () => {
  assert.equal(Pure.utcOffsetLabel(-300), "UTC-5");
  assert.equal(Pure.utcOffsetLabel(-240), "UTC-4");
  assert.equal(Pure.utcOffsetLabel(480), "UTC+8");
});
test("exchangeLabel normalize, missing explicit", () => {
  assert.equal(Pure.exchangeLabel("NasdaqGS", "NMS"), "NASDAQ");
  assert.equal(Pure.exchangeLabel("", "NYQ"), "NYSE");
  assert.equal(Pure.exchangeLabel("NYSEArca", "PCX"), "NYSE Arca");
  assert.equal(Pure.exchangeLabel("", ""), "未填寫");
  assert.equal(Pure.exchangeLabel("Some Exchange", ""), "Some Exchange");
});
test("compactVolume rounding carries unit", () => {
  assert.equal(Pure.compactVolume(999999), "1.00M");
  assert.equal(Pure.compactVolume(999999999), "1.0B");
  assert.equal(Pure.compactVolume(999.6), "1.00K");
  assert.equal(Pure.compactVolume(999499), "999.50K");
});
test("changeDisplay -0.00 neutral", () => {
  assert.deepEqual(Pure.changeDisplay(-0.004), { text: "0.00", cls: "neutral", value: 0 });
  assert.deepEqual(Pure.changeDisplay(-0.004, "%"), { text: "0.00%", cls: "neutral", value: 0 });
  assert.equal(Pure.changeDisplay(-0.01).cls, "down");
  assert.equal(Pure.changeDisplay(1.234).text, "1.23");
  assert.equal(Pure.changeDisplay(null).text, "未填寫");
});
test("v0.1.7 tick label day boundary shows date", () => {
  const p = { y: "2026", mo: "12", d: "24", h: "07", mi: "00" };
  assert.equal(Pure.tickLabel(p, 2, true), "12/24");
  assert.equal(Pure.tickLabel(p, 1, true), "12/24");
  assert.equal(Pure.tickLabel(p, 3, true), "07:00");
  assert.equal(Pure.tickLabel(p, 3, false), "12/24");
});

test("區間按鈕：週期對應與依日期計算根數", () => {
  assert.deepEqual(Pure.RANGE_PRESETS.map((p) => `${p.id}:${p.interval}`),
    ["1D:1m", "5D:5m", "1M:30m", "3M:60m", "6M:4h", "YTD:1d", "1Y:1d", "5Y:1wk", "All:1mo"]);
  const ymd = (t) => {
    const d = new Date(t * 1000);
    return { y: d.getUTCFullYear(), mo: d.getUTCMonth() + 1, d: d.getUTCDate() };
  };
  // 三個交易日，各 3/2/4 根（中間為提早收盤）
  const at = (m, d, h) => Date.UTC(2026, m - 1, d, h) / 1000;
  const intraday = [at(12, 23, 14), at(12, 23, 15), at(12, 23, 16), at(12, 24, 14), at(12, 24, 15),
    at(12, 28, 14), at(12, 28, 15), at(12, 28, 16), at(12, 28, 17)];
  assert.equal(Pure.barsForRangePreset("1D", intraday, ymd), 4);
  assert.equal(Pure.barsForRangePreset("5D", intraday, ymd), 9);
  // 日線：2025-12-30 起逐日到 2026-12-28
  const daily = [];
  for (let t = Date.UTC(2025, 11, 30) / 1000; t <= at(12, 28, 0); t += 86400) daily.push(t);
  assert.equal(Pure.barsForRangePreset("YTD", daily, ymd), daily.length - 2);
  assert.equal(Pure.barsForRangePreset("3M", daily, ymd), 92); // 9/28 起
  assert.equal(Pure.barsForRangePreset("All", daily, ymd), daily.length);
  assert.equal(Pure.barsForRangePreset("bogus", daily, ymd), null);
  assert.equal(Pure.barsForRangePreset("1D", [], ymd), null);
});
test("指標設定遷移到 v18", () => {
  const defaults = { defaults_version: 18, ma: false, ma_periods: [5, 10, 20, 60], ema: false,
    vwap: false, bollinger: false, envelope: true, volume: true, rsi: true };
  const m = Pure.migrateIndicatorSettings;
  // v17 按下的 MA 按鍵改為一般指標，不遺失
  const v17 = m({ defaults_version: 17, ma: true, ma_periods: [5, 10, 20, 60], ma_shown: [20, 5], ema: true }, defaults);
  assert.equal(v17.ma, true);
  assert.deepEqual(v17.ma_periods, [5, 20]);
  assert.equal(v17.ema, true);
  assert.ok(!("ma_shown" in v17));
  assert.equal(m({ defaults_version: 17, ma_shown: [] }, defaults).ma, false);
  // v18 原樣保留
  assert.equal(m({ ...defaults, ma: true, volume: false }, defaults).volume, false);
  // 更舊：疊加線全關
  const old = m({ ma: true, ema: true, bollinger: true, envelope: false }, defaults);
  assert.ok(!old.ma && !old.ema && !old.bollinger && old.envelope);
  assert.deepEqual(m(null, defaults), defaults);
});
