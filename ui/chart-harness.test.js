"use strict";
/* 不需瀏覽器/Tauri，直接抽取 ui/app.js 的類別與函式驗證：
   - BandFillSeries 以 lightweight-charts v4.2.3 實際呼叫形狀驗證填色
   - logo 重試狀態機
   - 頁面元素、圖示與移除項目的結構檢查 */
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const Pure = require("./pure.js");

const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
const css = fs.readFileSync(path.join(__dirname, "styles.css"), "utf8");

function extract(startMarker, endMarker) {
  const a = app.indexOf(startMarker);
  assert.ok(a >= 0, `missing ${startMarker}`);
  const b = app.indexOf(endMarker, a);
  assert.ok(b > a, `missing end ${endMarker}`);
  return app.slice(a, b);
}

// --- BandFill 實際類別 ---
const bandCode = extract("class BandFillRenderer", "function bandValueAt");
const bandFillSegments = Pure.bandFillSegments;
const bandFillColor = () => "rgba(41,98,255,0.13)";
const { BandFillSeries } = eval(`${bandCode}; ({ BandFillSeries })`);

for (const [name, base] of [["ANT", 137.85], ["TSM", 347.09]]) {
  const series = new BandFillSeries();
  assert.equal(series.zOrder(), "bottom", `${name} band fill below candles`);
  assert.equal(series.isWhitespace({ time: 1 }), true);
  assert.deepEqual(series.priceValueBuilder({ upper: base + 3, lower: base - 3 }), [base + 3, base - 3]);
  const bars = Array.from({ length: 140 }, (_, i) => ({
    x: 10 + i * 9,
    time: 1_700_000_000 + i * 1800,
    originalData: { time: 1_700_000_000 + i * 1800, upper: base + 3 + Math.sin(i / 9), lower: base - 3 + Math.sin(i / 9) },
  }));
  // 函式庫實際形狀：第一參數物件含 bars 陣列，第二參數 options（舊版誤呼叫 options.bars()）
  series.update({ bars, barSpacing: 9, visibleRange: { from: 0, to: 139 } }, { color: "#2962ff" });
  let fills = 0;
  const coords = [];
  const ctx = {
    fillStyle: "",
    beginPath() {}, moveTo(x, y) { coords.push([x, y]); }, lineTo(x, y) { coords.push([x, y]); },
    closePath() {}, fill() { fills++; },
  };
  const target = { useMediaCoordinateSpace(fn) { fn({ context: ctx }); } };
  const priceToCoordinate = (price) => 400 - (price - (base - 10)) * 10;
  series.renderer().draw(target, priceToCoordinate);
  assert.equal(fills, 1, `${name} band fill drawn once`);
  assert.ok(coords.length >= 280, `${name} band path points ${coords.length}`);
  assert.ok(coords.every(([x, y]) => x >= 0 && x <= 1300 && y >= 0 && y <= 600),
    `${name} band coords inside visible pane`);
  // whitespace / 空 bars 不丟例外
  series.update({ bars: [{ x: 0, time: 1, originalData: { time: 1 } }], barSpacing: 9, visibleRange: null }, {});
  series.renderer().draw(target, priceToCoordinate);
  series.update(null, {});
  series.renderer().draw(target, priceToCoordinate);
}

// 主系列最後建立（overlay/band 之後），蠟燭不被帶狀填色蓋住
assert.ok(app.indexOf("addCustomSeries(new BandFillSeries()") < app.indexOf("addCandlestickSeries"),
  "band fill created before candlestick series");
assert.ok(!/^\s*this\._data = seriesData\.bars\(\)/m.test(app), "old wrong custom-series API removed");
assert.ok(!/^\s*drawBackground\(/m.test(app), "drawBackground (never called by library) removed");

// --- 頁面結構 ---
const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
const icons = fs.readFileSync(path.join(__dirname, "icons.js"), "utf8");
const ids = new Set([...html.matchAll(/ id="([^"]+)"/g)].map((m) => m[1]));
for (const [, id] of app.matchAll(/\$\("([^"]+)"\)/g)) assert.ok(ids.has(id), `index.html missing #${id}`);
for (const [, name] of html.matchAll(/data-icon="([^"]+)"/g)) {
  assert.ok(new RegExp(`\\b${name}: "M`).test(icons), `missing icon ${name}`);
}
const wlHead = html.match(/<table id="watchlist">[\s\S]*?<\/thead>/)[0];
assert.deepEqual([...wlHead.matchAll(/<th [^>]*>([^<]+)</g)].map((m) => m[1]), ["Symbol", "Last", "Chg", "Chg%", "Vol"]);
// 成交量疊在主圖，且先於 K 線建立
assert.ok(app.indexOf('priceScaleId: "volume"') < app.indexOf("addCandlestickSeries"));
// 已移除的功能不得殘留
for (const gone of ["price-box", "data-ma-toggle", "panel-splitter", "data-panel-pop", "replay-slider",
  "btn-reset-layout", "btn-refresh", "wl-refresh", "status-bar", "tech-note", "cell-head"]) {
  assert.ok(!app.includes(gone) && !html.includes(gone) && !css.includes(gone), `removed feature left: ${gone}`);
}

// --- v0.1.4 logo 狀態機實際執行（抽 app.js 真函式 + mock invoke/timer）---
function makeLogoEnv(responder) {
  const calls = [], toasts = [], timers = [];
  const state = {
    logos: new Map(), logoErrors: new Map(), logoPending: new Set(),
    logoRetry: new Map(), logoNotFound: new Set(), logoNoRetry: new Set(),
    logoWarningToasted: new Set(), cells: [], activeCell: 0,
    replay: { active: false }, dividendInfo: null, dividendSymbol: null,
  };
  const invoke = async (_cmd, args) => {
    calls.push([...args.symbols]);
    return responder(args.symbols, calls.length);
  };
  const toast = (msg) => toasts.push(msg);
  const softError = () => {};
  const searchHits = { items: [] };
  const renderWatchlist = () => {};
  const renderDetail = () => {};
  const renderSearchHits = () => {};
  const renderDividend = () => {};
  const $ = () => null;
  const setTimeout = (fn, delay) => { timers.push({ fn, delay }); return timers.length; };
  const clearTimeout = () => {};
  const code = extract("function toastLogoWarning", "/* 網路恢復/回到前景");
  const api = eval(`${code}; ({ ensureLogos, scheduleLogoRetry, clearLogoRetry })`);
  return { state, calls, toasts, timers, ...api };
}

(async () => {
  // 過期舊圖暫用：未到期不抓、force 真抓、計時器到點再抓、換新圖清重試
  const stale = { symbol: "TSM", data_uri: "data:old", retryable: true, warning: "過期暫用" };
  const queue = [[stale], [stale],
    [{ symbol: "TSM", data_uri: "data:new", retryable: false }],
    [stale]];
  const env = makeLogoEnv(() => queue.shift());
  env.state.logos.set("TSM", "data:old");
  env.state.logoRetry.set("TSM", { attempts: 2, nextAt: Date.now() + 60000, timer: null });
  await env.ensureLogos(["TSM"]); // 未到期、非 force：不抓
  assert.equal(env.calls.length, 0, "stale logo waits for backoff when not forced");
  await env.ensureLogos(["TSM"], { force: true }); // 舊圖不得被 filter 濾掉
  assert.deepEqual(env.calls, [["TSM"]], "force refetch executes despite stale logo present");
  assert.equal(env.toasts.length, 1, "stale warning toasts once");
  assert.equal(env.timers.length, 1, "stale retry scheduled");
  assert.equal(env.timers[0].delay, Pure.logoRetryDelayMs(2), "stale retry backoff delay");
  await env.timers[0].fn(); // 退避到點：真的再抓
  assert.equal(env.calls.length, 2, "timer refetch executes");
  assert.equal(env.toasts.length, 1, "same symbol warning not toasted every retry");
  assert.equal(env.state.logos.get("TSM"), "data:old", "stale logo retained while retrying");
  await env.timers[1].fn(); // 抓到新圖
  assert.equal(env.calls.length, 3);
  assert.equal(env.state.logos.get("TSM"), "data:new", "new logo replaces stale");
  assert.ok(!env.state.logoRetry.has("TSM"), "retry cleared after fresh logo");
  // 成功後再次過期失敗：warning 可再跳一次（節流不是永久封口）
  env.state.logoRetry.set("TSM", { attempts: 0, nextAt: 0, timer: null });
  await env.ensureLogos(["TSM"], { force: true });
  assert.equal(env.toasts.length, 2, "warning toasts again after a success");

  // 後端驗證失敗 retryable=false：不排退避、force 也不無限重試
  const bad = makeLogoEnv(() => [{
    symbol: "BAD!", data_uri: null, retryable: false, not_found: false,
    error: "代號格式不正確",
  }]);
  await bad.ensureLogos(["BAD!"]);
  assert.equal(bad.calls.length, 1);
  assert.equal(bad.timers.length, 0, "invalid symbol schedules no retry");
  assert.ok(!bad.state.logoRetry.has("BAD!"), "invalid symbol has no retry record");
  assert.ok(bad.state.logoNoRetry.has("BAD!"), "invalid symbol marked no-retry");
  await bad.ensureLogos(["BAD!"], { force: true });
  assert.equal(bad.calls.length, 1, "invalid symbol not refetched even when forced");
  assert.ok(!String(bad.state.logoErrors.get("BAD!")).includes("將自動重試"),
    "invalid symbol error does not promise retry");

  // 暫時失敗仍排重試（守衛不誤殺）；後端未回結果保留舊圖
  const tmp = makeLogoEnv((syms, n) => (n === 1
    ? [{ symbol: "NVDA", data_uri: null, retryable: true, error: "斷網" }]
    : []));
  await tmp.ensureLogos(["NVDA"]);
  assert.equal(tmp.timers.length, 1, "transient failure still schedules retry");
  tmp.state.logos.set("NVDA", "data:old");
  await tmp.timers[0].fn();
  assert.equal(tmp.state.logos.get("NVDA"), "data:old",
    "missing backend result does not downgrade stale logo to letter");


  console.log("chart-harness: all assertions passed");
})().catch((e) => { console.error(e); process.exit(1); });
