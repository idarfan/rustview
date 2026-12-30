"use strict";
const invoke = window.__TAURI__.core.invoke;
const $ = (id) => document.getElementById(id);
const LC = window.LightweightCharts;
const Pure = window.RustViewPure; // ui/pure.js（index.html 在 app.js 之前載入）
const { bandFillSegments, rangeInfo } = Pure; // rangePosition 亦在 pure.js（測試覆蓋）

const INTERVAL_LABEL = {
  "1m": "1 分", "5m": "5 分", "15m": "15 分", "30m": "30 分",
  "60m": "1 小時", "4h": "4 小時", "1d": "日", "1wk": "週", "1mo": "月",
};
const INTRADAY = new Set(["1m", "5m", "15m", "30m", "60m", "4h"]);
const INTERVAL_SHORT = {
  "1m": "1m", "5m": "5m", "15m": "15m", "30m": "30m",
  "60m": "1h", "4h": "4h", "1d": "1D", "1wk": "1W", "1mo": "1M",
};
const CHART_TYPES = { candles: "K 線", ha: "Heikin Ashi", line: "折線", area: "面積" };
const UP = "#089981", DOWN = "#f23645", COMPARE_COLOR = "#ff9800";
const LINE_COLORS = ["#2962ff", "#ff6d00", "#ab47bc", "#089981", "#f23645", "#fdd835", "#42a5f5", "#ec407a"];
/* v0.1.6 書籤色票（TradingView 緞帶色）：red/blue/green/yellow/purple */
const BOOKMARK_HEX = { red: "#f23645", blue: "#2962ff", green: "#089981", yellow: "#f7b924", purple: "#9c27b0" };
const BOOKMARK_LABEL = { red: "紅", blue: "藍", green: "綠", yellow: "黃", purple: "紫" };
/* NYSE 行事曆規則推算（與後端 eastern.rs 同規則，涵蓋未來年份；
   特殊休市如國喪/天災無法預知）。日期以 UTC 天數運算避免時區偏移。 */
const DAY_MS = 86400000;
function nthWeekday(year, month, weekday, n) { // weekday: 0=日..6=六
  const first = Date.UTC(year, month - 1, 1);
  const offset = (weekday - new Date(first).getUTCDay() + 7) % 7;
  return first + (offset + (n - 1) * 7) * DAY_MS;
}
function lastWeekday(year, month, weekday) {
  const last = Date.UTC(year, month, 0);
  const offset = (new Date(last).getUTCDay() - weekday + 7) % 7;
  return last - offset * DAY_MS;
}
function easterSunday(year) { // computus（Anonymous Gregorian）
  const a = year % 19, b = Math.floor(year / 100), c = year % 100;
  const d = Math.floor(b / 4), e = b % 4, f = Math.floor((b + 8) / 25);
  const g = Math.floor((b - f + 1) / 3);
  const h = (19 * a + b - d - g + 15) % 30;
  const i = Math.floor(c / 4), k = c % 4;
  const l = (32 + 2 * e + 2 * i - h - k) % 7;
  const m = Math.floor((a + 11 * h + 22 * l) / 451);
  const month = Math.floor((h + l - 7 * m + 114) / 31);
  const day = ((h + l - 7 * m + 114) % 31) + 1;
  return Date.UTC(year, month - 1, day);
}
function observedDate(year, month, day) { // 週六→週五、週日→週一
  const t = Date.UTC(year, month - 1, day);
  const wd = new Date(t).getUTCDay();
  return wd === 6 ? t - DAY_MS : wd === 0 ? t + DAY_MS : t;
}
function nyseHolidayMs(year, month, day) {
  const t = Date.UTC(year, month - 1, day);
  const newYear = Date.UTC(year, 0, 1);
  const newYearObserved = new Date(newYear).getUTCDay() === 6 ? null // 元旦週六不補休
    : new Date(newYear).getUTCDay() === 0 ? newYear + DAY_MS : newYear;
  const holidays = [
    newYearObserved, nthWeekday(year, 1, 1, 3), nthWeekday(year, 2, 1, 3),
    easterSunday(year) - 2 * DAY_MS, lastWeekday(year, 5, 1),
    year >= 2022 ? observedDate(year, 6, 19) : null,
    observedDate(year, 7, 4), nthWeekday(year, 9, 1, 1),
    nthWeekday(year, 11, 4, 4), observedDate(year, 12, 25),
  ];
  return holidays.includes(t);
}
function nyseEarlyCloseMs(year, month, day) {
  if (nyseHolidayMs(year, month, day)) return false;
  const t = Date.UTC(year, month - 1, day);
  if (t === nthWeekday(year, 11, 4, 4) + DAY_MS) return true; // 感恩節次日
  const wd = new Date(t).getUTCDay();
  if (month === 12 && day === 24 && wd >= 1 && wd <= 4) return true;
  if (month === 7 && day === 3) {
    const jul4wd = new Date(Date.UTC(year, 6, 4)).getUTCDay();
    if (jul4wd >= 2 && jul4wd <= 5) return true;
  }
  return false;
}

const state = {
  theme: "dark",
  layout: 1,
  chartType: "candles",
  prePost: false, // v0.1.1 預設關閉（盤前盤後零量 indicative 垃圾根亂圖）
  settings: null,
  cells: [],
  activeCell: 0,
  watchlist: [],
  watchlists: [], // [{id,name,symbols}] v0.1.1 多份清單
  activeListId: null,
  quotes: new Map(),
  quoteNotice: "", // 即時來源目前的問題
  quotesFailed: false, // 最近一次報價失敗：沒有舊價的列顯示失敗，不停在「載入中」
  prevPrices: new Map(),
  sortKey: null,
  sortAsc: true,
  bookmarks: {}, // 目前清單 symbol -> 書籤顏色（DB 每清單獨立）
  bookmarkFilter: "all", // all | red/blue/green/yellow/purple | none
  layoutName: "Unnamed",
  rightTab: "watchlist",
  rightOpen: true,
  wlRatio: 0.5, // Watchlist 佔右欄高度比例
  taExpanded: false,
  showVol: true, // Watchlist 成交量欄
  alerts: [],
  taInterval: null, // null = 跟隨主圖
  taSymbol: null,
  compareSymbol: null,
  tool: "cursor",
  drawings: [],
  drawingsSymbol: null,
  selectedDrawing: null,
  drawingStacks: new Map(), // symbol -> {undo:[], redo:[]}（B1 綁代號）
  drawingBusy: false,
  rightWidth: 360,
  subpaneHeights: {}, // 指標名 -> 高度
  logos: new Map(), // symbol -> data URI 或 null（暫態 fallback 首字母）
  logoErrors: new Map(), // symbol -> 失敗原因（title 明示）
  logoPending: new Set(),
  logoRetry: new Map(), // symbol -> {attempts, nextAt, timer} 暫時失敗退避重試（含過期舊圖重抓）
  logoNotFound: new Set(), // 確定查無（指數等），session 內不重試
  logoNoRetry: new Set(), // 後端驗證失敗等 retryable=false，session 內不重試
  logoWarningToasted: new Set(), // 同代號 logo warning session 內只跳一次，抓到新圖才清除
  gridCols: [1, 1], // 多圖欄比例
  gridRows: [1, 1], // 多圖列比例
  replay: { active: false, index: 0, playing: false, timer: null, picking: false, bundle: null, rating: null, bundleIndex: null, ratingIndex: null, savedRange: null },
  seq: { search: 0, quotes: 0, ta: 0, drawings: 0, compare: 0, settings: 0, replay: 0, layouts: 0, alerts: 0, dividend: 0 },
  highlightSymbol: null, // 新增代號高亮（重繪保留，計時清除）
  highlightTimer: null,
  addingSymbols: new Set(), // 新增代號 in-flight 防護（listId:symbol）
  dividendSymbol: null,
  dividendInfo: null, // 最近除息資料（logo 到達重繪用）
  refreshTick: 0, // 自動刷新節流計數（非作用中格隔次刷新）
};

function toast(msg, isError) {
  const el = document.createElement("div");
  el.className = "toast" + (isError ? " error" : "");
  el.textContent = msg;
  $("toasts").appendChild(el);
  setTimeout(() => el.remove(), isError ? 8000 : 5000);
}
/* 背景作業（自動刷新等）的錯誤：同類 5 分鐘內只通知一次 */
const softErrorAt = new Map();
/* 自動刷新偶爾失敗一次時畫面仍有上次的資料，連續失敗兩次才通知 */
const refreshFails = new Map();
function refreshResult(kind, error) {
  const fails = error ? (refreshFails.get(kind) || 0) + 1 : 0;
  refreshFails.set(kind, fails);
  if (fails >= 2) softError(`${kind}，畫面為先前資料，會繼續自動重試`, error);
}
function softError(kind, e) {
  const now = Date.now();
  if (now - (softErrorAt.get(kind) ?? -Infinity) < 300_000) return;
  softErrorAt.set(kind, now);
  toast(`${kind}：${e}`, true);
}
// F17：外部字串進 innerHTML / 屬性前一律跳脫
function esc(s) {
  return String(s ?? "").replace(/&/g, "&amp;").replace(/</g, "&lt;")
    .replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");
}
function fmt(n, digits) {
  if (n === null || n === undefined || Number.isNaN(Number(n))) return "未填寫";
  return Number(n).toLocaleString("en-US", {
    minimumFractionDigits: digits ?? 2, maximumFractionDigits: digits ?? 2,
  });
}
function signedFmt(n) {
  if (n === null || n === undefined || Number.isNaN(Number(n))) return "未填寫";
  return (n >= 0 ? "+" : "") + fmt(n);
}
const fmtVol = Pure.compactVolume;
/* F2：時間一律美東（ET），狀態列另給台北對照 */
function tzParts(unix, timeZone) {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone, year: "numeric", month: "2-digit", day: "2-digit",
    hour: "2-digit", minute: "2-digit", hour12: false,
  }).formatToParts(new Date(unix * 1000));
  const get = (t) => parts.find((p) => p.type === t)?.value || "";
  return { y: get("year"), mo: get("month"), d: get("day"), h: String(Number(get("hour")) % 24).padStart(2, "0"), mi: get("minute") };
}
function fmtTime(unix) {
  if (!unix) return "未填寫";
  const p = tzParts(unix, "America/New_York");
  return `${p.y}-${p.mo}-${p.d} ${p.h}:${p.mi} ET`;
}
function fmtTimeTaipei(unix) {
  if (!unix) return "未填寫";
  const p = tzParts(unix, "Asia/Taipei");
  return `${p.y}-${p.mo}-${p.d} ${p.h}:${p.mi} 台北`;
}
function fmtDateET(unix) {
  if (!unix) return "未填寫";
  const p = tzParts(unix, "America/New_York");
  return `${p.y}-${p.mo}-${p.d}`;
}
function iconColor(symbol) {
  let h = 0;
  for (const ch of String(symbol)) h = (h * 31 + ch.charCodeAt(0)) % 360;
  return `hsl(${h},55%,42%)`;
}
/* v0.1.1 真公司 logo：後端查 TradingView logoid+SVG、本機快取，
   前端以 <img> data URI 顯示（不 innerHTML 注入外部 SVG）；
   查無/失敗 fallback 首字母色塊並以 title 明示原因。 */
function symIcon(symbol) {
  const uri = state.logos.get(symbol);
  if (uri) {
    const err = state.logoErrors.get(symbol);
    const title = err ? `${symbol}：${err}` : symbol; // 過期舊圖暫用時 title 明示，不靠重複 toast
    return `<span class="sym-icon logo" title="${esc(title)}"><img src="${uri}" alt=""></span>`;
  }
  const letter = String(symbol).replace(/^\^/, "").charAt(0) || "?";
  const err = state.logoErrors.get(symbol);
  const title = err ? `${symbol}：logo ${err}，顯示首字母` : symbol;
  return `<span class="sym-icon" style="background:${iconColor(symbol)}" title="${esc(title)}">${esc(letter)}</span>`;
}
function toastLogoWarning(symbol, warning) {
  if (!warning || state.logoWarningToasted.has(symbol)) return; // 持續失敗只跳一次，不每 5 分鐘跳
  state.logoWarningToasted.add(symbol);
  toast(`${symbol} logo：${warning}`, true); // 快取失敗不吞，後續同代號靠 icon title 明示
}
function scheduleLogoRetry(symbols) {
  for (const sym of symbols) {
    if (state.logoNotFound.has(sym) || state.logoNoRetry.has(sym)) continue;
    const rec = state.logoRetry.get(sym) || { attempts: 0, nextAt: 0, timer: null };
    const delay = Pure.logoRetryDelayMs(rec.attempts);
    rec.attempts += 1;
    rec.nextAt = Date.now() + delay;
    clearTimeout(rec.timer);
    rec.timer = setTimeout(() => ensureLogos([sym], { force: true }), delay);
    state.logoRetry.set(sym, rec);
  }
}
function clearLogoRetry(sym) {
  const rec = state.logoRetry.get(sym);
  if (rec) clearTimeout(rec.timer);
  state.logoRetry.delete(sym);
}
/* v0.1.4 icon 一個不能少：暫時失敗（斷網/來源暫時錯誤）session 內退避
   重試，刷新/網路恢復（online）/回到前景立即重試；確定查無才停在首字母。
   force=true 繞過退避等待（手動刷新/online/計時器到點）。 */
async function ensureLogos(symbols, opts = {}) {
  const now = Date.now();
  const want = [...new Set((symbols || []).filter(Boolean))].filter((sym) => {
    if (state.logoPending.has(sym) || state.logoNotFound.has(sym)
        || state.logoNoRetry.has(sym)) return false;
    const rec = state.logoRetry.get(sym);
    if (state.logos.get(sym) && !rec) return false; // 已有新鮮真 logo 且無待重抓
    if (!state.logos.has(sym)) return true; // 從未抓過
    // 首字母暫態或過期舊圖暫用（rec 存在）：退避到期或 force 真的重抓
    return opts.force || !rec || now >= rec.nextAt;
  });
  if (!want.length) return;
  want.forEach((sym) => state.logoPending.add(sym));
  const retryLater = [];
  try {
    const results = await invoke("fetch_logos", { symbols: want });
    const seen = new Set();
    for (const r of results) {
      seen.add(r.symbol);
      if (r.data_uri) {
        state.logos.set(r.symbol, r.data_uri);
        if (r.retryable) {
          // 過期舊圖暫用：保留 warning 供 icon title，仍退避重抓新圖
          if (r.warning || r.error) state.logoErrors.set(r.symbol, r.warning || r.error);
          retryLater.push(r.symbol);
        } else {
          state.logoErrors.delete(r.symbol);
          state.logoWarningToasted.delete(r.symbol); // 抓到新圖後，未來新失敗可再跳一次
          clearLogoRetry(r.symbol);
        }
      } else if (r.not_found) {
        if (!state.logos.get(r.symbol)) state.logos.set(r.symbol, null);
        state.logoNotFound.add(r.symbol);
        clearLogoRetry(r.symbol);
        if (r.error) state.logoErrors.set(r.symbol, r.error);
      } else if (r.retryable === false) {
        // 後端驗證失敗等不可重試：不排退避，無效代號不無限重試
        if (!state.logos.get(r.symbol)) state.logos.set(r.symbol, null);
        state.logoNoRetry.add(r.symbol);
        clearLogoRetry(r.symbol);
        if (r.error) state.logoErrors.set(r.symbol, r.error);
      } else {
        // 暫時失敗：首字母只是暫態，排退避重試，不永久停留；已有舊圖不降級
        if (!state.logos.get(r.symbol)) state.logos.set(r.symbol, null);
        if (r.error) state.logoErrors.set(r.symbol, `${r.error}（將自動重試）`);
        retryLater.push(r.symbol);
      }
      toastLogoWarning(r.symbol, r.warning);
    }
    for (const sym of want) {
      if (!seen.has(sym)) { // 後端未回該代號不靜默，視為暫時失敗重試；已有舊圖保留
        if (!state.logos.get(sym)) state.logos.set(sym, null);
        state.logoErrors.set(sym, "logo 抓取未回結果（將自動重試）");
        retryLater.push(sym);
      }
    }
  } catch (e) {
    for (const sym of want) {
      if (!state.logos.get(sym)) state.logos.set(sym, null);
      state.logoErrors.set(sym, `抓取失敗（${e}，將自動重試）`);
      retryLater.push(sym);
    }
    softError("公司 logo 抓取失敗，將自動重試", e);
  } finally {
    want.forEach((sym) => state.logoPending.delete(sym));
  }
  if (retryLater.length) scheduleLogoRetry(retryLater);
  renderWatchlist();
  const cell = state.cells[state.activeCell];
  if (cell?.data) { renderDetail(cell); cell.renderLegend(cell.legendCandle || cell.displayCandles().at(-1)); }
  if (searchHits.items.length) renderSearchHits();
  if (!state.replay.active && state.dividendInfo
      && state.dividendInfo.symbol === state.dividendSymbol) {
    renderDividend(state.dividendInfo);
  }
}
/* 網路恢復/回到前景：所有暫時失敗的 logo 立即重試 */
function retryFailedLogos() {
  const failed = [...state.logoRetry.keys()];
  if (failed.length) ensureLogos(failed, { force: true });
}
window.addEventListener("online", () => {
  retryFailedLogos();
  refreshQuotes({ silent: true });
});
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) retryFailedLogos();
});
const SYMBOL_ALIASES = { VIX: "^VIX", SPX: "^GSPC", DJI: "^DJI", NDX: "^NDX", RUT: "^RUT", TNX: "^TNX" };
function validateSymbol(raw) {
  let sym = String(raw || "").trim().toUpperCase();
  // VIX -> ^VIX、BRK.B -> BRK-B（與後端 normalize_symbol 一致）
  sym = SYMBOL_ALIASES[sym] || sym.replace(/^(.+)\.([ABC])$/, "$1-$2");
  const body = sym.startsWith("^") ? sym.slice(1) : sym;
  if (!/^[A-Z0-9.^\-]{1,15}$/.test(sym) || !body || body.includes("^")
      || !/^[A-Z0-9]/.test(body) || !/[A-Z0-9]$/.test(body)
      || /[^A-Z0-9][^A-Z0-9]/.test(body)) { // 與後端 validate_symbol 同一規則
    toast(`代號格式不正確：「${raw}」（英數字與 . ^ -，^ 僅開頭一個、. - 不在首尾或連續，最多 15 字）`, true);
    return null;
  }
  return sym;
}
/* G5：NYSE 假日 / 提早收盤；時段判定在 pure.js marketSession（可測） */
function easternParts(date = new Date()) {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone: "America/New_York", weekday: "short", year: "numeric",
    month: "2-digit", day: "2-digit", hour: "numeric", minute: "numeric",
    second: "numeric", hour12: false,
  }).formatToParts(date);
  const get = (t) => parts.find((x) => x.type === t)?.value;
  const wdMap = { Sun: 0, Mon: 1, Tue: 2, Wed: 3, Thu: 4, Fri: 5, Sat: 6 };
  return {
    weekday: wdMap[get("weekday")], y: Number(get("year")),
    mo: Number(get("month")), d: Number(get("day")),
    h: Number(get("hour")) % 24, mi: Number(get("minute")), sec: Number(get("second")),
  };
}
function sessionInfo(date = new Date()) {
  const p = easternParts(date);
  return Pure.marketSession({
    weekday: p.weekday, minutes: p.h * 60 + p.mi,
    holiday: nyseHolidayMs(p.y, p.mo, p.d),
    earlyClose: nyseEarlyCloseMs(p.y, p.mo, p.d),
  });
}
/* 美東 UTC 偏移分鐘（夏令 -240、冬令 -300）：以 ET 牆鐘反推，不寫死 */
function easternOffsetMinutes(date = new Date()) {
  const p = easternParts(date);
  const wallAsUtc = Date.UTC(p.y, p.mo - 1, p.d, p.h, p.mi, p.sec);
  return Math.round((wallAsUtc - date.getTime()) / 60000);
}
function clockText(date = new Date()) {
  const p = easternParts(date);
  const pad = (n) => String(n).padStart(2, "0");
  return `${pad(p.h)}:${pad(p.mi)}:${pad(p.sec)} ${Pure.utcOffsetLabel(easternOffsetMinutes(date))}　${sessionInfo(date).short}`;
}
let lastSessionKind = null;
function updateClock() {
  $("clock").textContent = clockText();
  const kind = sessionInfo().kind;
  if (lastSessionKind !== null && kind !== lastSessionKind) {
    // 時段切換：標頭徽章/軸標籤/圖例即時更新，不等 30 秒刷新
    state.cells.forEach((c) => {
      if (c.data) {
        c.renderLegend(c.legendCandle || c.displayCandles().at(-1));
        c.updateAxisLabels();
      }
    });
  }
  lastSessionKind = kind;
}

function chartOptions(interval, axisWidth = 72) {
  const dark = state.theme === "dark";
  const intraday = INTRADAY.has(interval);
  return {
    layout: {
      background: { color: dark ? "#0f0f0f" : "#ffffff" },
      textColor: dark ? "#dbdbdb" : "#131722",
    },
    grid: {
      vertLines: { color: dark ? "rgba(255,255,255,.06)" : "rgba(46,46,46,.06)" },
      horzLines: { color: dark ? "rgba(255,255,255,.06)" : "rgba(46,46,46,.06)" },
    },
    crosshair: { mode: LC.CrosshairMode.Normal },
    // F2 主圖/副圖價格軸同寬：依標籤量測估寬統一 minimumWidth（72-120），
    // 所有窗格軸寬一致，K 線與量柱/RSI 垂直對齊；autoScale 依可見 K 線
    rightPriceScale: {
      borderColor: dark ? "#2e2e2e" : "#e0e3eb", minimumWidth: axisWidth,
      autoScale: true, scaleMargins: { top: 0.08, bottom: 0.08 },
    },
    leftPriceScale: { borderColor: dark ? "#2e2e2e" : "#e0e3eb", minimumWidth: axisWidth, visible: false },
    timeScale: {
      borderColor: dark ? "#2e2e2e" : "#e0e3eb", timeVisible: true, secondsVisible: false,
      tickMarkFormatter: (time, tickMarkType) => {
        const p = tzParts(time, "America/New_York");
        return Pure.tickLabel(p, tickMarkType, intraday);
      },
    },
    // 日線以上只有日期有意義，不顯示時刻
    localization: { locale: "zh-TW", timeFormatter: (time) => (intraday ? fmtTime(time) : fmtDateET(time)) },
  };
}
/* 比較線左軸可見性統一判斷（render/副圖/主題切換共用，v0.1.4） */
function compareLeftVisible(cell) {
  return Pure.leftScaleVisible(
    state.compareSymbol, cell.index, !!(cell.compareData?.candles?.length));
}
/* 標籤實際文字寬量測（canvas measureText），軸寬估算不只數字元 */
let measureCtx = null;
function measureLabelWidth(text) {
  try {
    if (!measureCtx) measureCtx = document.createElement("canvas").getContext("2d");
    measureCtx.font = "12px -apple-system, 'Segoe UI', Roboto, sans-serif";
    return measureCtx.measureText(String(text)).width;
  } catch { return String(text).length * 7.5; }
}
function alignPoints(points, times) {
  // F1：補齊主圖時間軸 whitespace，logical range 同步才對齊
  const byTime = new Map((points || []).map((p) => [p.time, p]));
  return times.map((t) => {
    const p = byTime.get(t);
    return p && Pure.isFiniteNumber(p.value) ? { time: t, value: p.value } : { time: t };
  });
}

/* ---------- 帶狀指標（Env/布林）v0.1.1 比照 TradingView ----------
   藍上下軌 #2962FF + 深藍半透明填色 + 橘中軌 #FF6D00，線寬 1。
   填色用 lightweight-charts custom series 的 background 層，位於 K 線之下，
   座標由圖表同步（縮放/捲動/回放/多圖/主題/刷新皆跟隨）。 */
const BAND_EDGE = "#2962ff";
const BAND_MID = "#ff6d00";
function bandFillColor() {
  return state.theme === "dark" ? "rgba(41,98,255,0.13)" : "rgba(41,98,255,0.10)";
}
/* bandFillSegments 在 ui/pure.js（NaN/Infinity/null 斷段，ui/pure.test.js 覆蓋） */
class BandFillRenderer {
  constructor() { this._data = []; }
  update(data) { this._data = Array.isArray(data) ? data : []; }
  draw(target, priceToCoordinate) {
    target.useMediaCoordinateSpace((scope) => {
      const ctx = scope.context;
      ctx.fillStyle = bandFillColor();
      for (const seg of bandFillSegments(this._data)) {
        ctx.beginPath();
        let started = false;
        for (const p of seg) {
          const y = priceToCoordinate(p.upper);
          if (y === null) continue;
          if (!started) { ctx.moveTo(p.x, y); started = true; }
          else ctx.lineTo(p.x, y);
        }
        if (!started) continue;
        for (let i = seg.length - 1; i >= 0; i--) {
          const y = priceToCoordinate(seg[i].lower);
          if (y === null) continue;
          ctx.lineTo(seg[i].x, y);
        }
        ctx.closePath();
        ctx.fill();
      }
    });
  }
  // lightweight-charts v4.2.3 custom series 只呼叫 draw(target, priceToCoordinate)；
  // zOrder bottom 保證填色在 K 線之下（舊版畫 drawBackground 永遠不會被呼叫）。
}
class BandFillSeries {
  constructor() { this._renderer = new BandFillRenderer(); }
  priceValueBuilder(plotRow) { return [plotRow.upper, plotRow.lower]; }
  isWhitespace(data) { return !Pure.isFiniteNumber(data.upper) || !Pure.isFiniteNumber(data.lower); }
  renderer() { return this._renderer; }
  // v4.2.3 實際呼叫：update({ bars: [...], barSpacing, visibleRange }, options)
  // bars 是陣列、第二參數是 options；舊版誤呼叫 seriesData.bars() 會丟例外，
  // 中斷主圖 series 繪製（軸與標籤在、K 線/MA/Env 全不見，副圖獨立 chart 正常）。
  update(data) {
    const bars = Array.isArray(data?.bars) ? data.bars : [];
    this._renderer.update(bars.map((bar) => ({
      x: bar.x,
      upper: bar.originalData?.upper,
      lower: bar.originalData?.lower,
    })));
  }
  defaultOptions() { return {}; }
  zOrder() { return "bottom"; }
}
/* 現價：報價與圖表資料取較新者，圖表、圖例、詳情一致 */
function livePrice(meta) {
  const q = state.quotes.get(meta.symbol);
  return q && !q.error && q.price && !(q.market_time < meta.market_time)
    ? { price: q.price, prev: q.prev_close ?? meta.prev_close, time: q.market_time, realtime: q.realtime }
    : { price: meta.price, prev: meta.prev_close, time: meta.market_time, realtime: false };
}
function bandValueAt(points, time) {
  // points 已依 time 排序；找 time 當根或之前最後一筆
  if (!points?.length || time === null || time === undefined) return null;
  let lo = 0, hi = points.length - 1, ans = null;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (points[mid].time <= time) { ans = Pure.isFiniteNumber(points[mid].value) ? points[mid].value : null; lo = mid + 1; }
    else hi = mid - 1;
  }
  return ans;
}

const MAIN_MIN_H = 140; // 主圖最小高度（副圖總高上限據此）
const EMPTY_BUNDLE = { overlay: [], bands: [], panes: [], last_values: [], warnings: [] };

/* ---------- 圖表格 ---------- */
class Cell {
  constructor(index, symbol, interval) {
    this.index = index;
    this.symbol = symbol || "AAPL";
    this.interval = interval || "30m";
    this.data = null;
    this.compareData = null;
    this.chart = null;
    this.mainSeries = null;
    this.overlaySeries = [];
    this.compareSeries = null;
    this.compareBaseTime = null;
    this.compareBaseIndex = null;
    this.compareTimer = null;
    this.subCharts = []; // {chart, mainHandler, subHandler}
    this.seq = 0;
    this.syncing = false;
    this.legendCandle = null;
    this.lastGood = null; // 最近一次載入成功的代號/週期
    this.comparePoints = [];
    this.lastTotal = 0; // keepRange 貼右緣跟隨判斷
    this.axisWidth = 72; // F2 主副圖統一軸寬（render 時依標籤量測）
    this.fitToken = 0; // v0.1.2 fit 後下一幀校正 token
    this.rangePreset = null; // 底部區間按鈕選中 id（1D/5D/.../All）
    this.pendingRangePreset = null; // 區間按鈕 id，換週期載入後套用
    this.axisLines = []; // 現價軸標籤 price lines（時段標籤+漲跌色）
    this.resizeObserver = null;
    this.buildDom();
  }
  buildDom() {
    const el = document.createElement("div");
    el.className = "cell";
    el.innerHTML = `
      <div class="chart-wrap">
        <div class="main-chart"></div>
        <div class="legend"></div>
        ${this.index === 0 ? '<canvas class="draw-canvas"></canvas>' : ""}
      </div>
      <div class="subpanes"></div>
      <div class="replay-mask hidden">回放中，退出後恢復</div>`;
    this.el = el;
    this.chartEl = el.querySelector(".main-chart");
    this.legendEl = el.querySelector(".legend");
    this.subEl = el.querySelector(".subpanes");
    this.canvas = el.querySelector(".draw-canvas");
    el.addEventListener("mousedown", (e) => { if (e.button === 0) setActiveCell(this.index); });
    // 圖表標頭書籤旗標（圖例 innerHTML 重繪，事件委派在 legend 容器）
    this.legendEl.addEventListener("click", (e) => {
      const flag = e.target.closest("[data-header-bookmark]");
      if (flag && !flag.disabled) cycleBookmark(state.activeListId, flag.dataset.headerBookmark);
      if (e.target.closest("[data-compare-remove]")) {
        state.compareSymbol = null;
        state.seq.compare++;
        this.compareData = null;
        this.render({ keepRange: true });
        saveUiState();
      }
    });
    this.chart = LC.createChart(this.chartEl, { ...chartOptions(this.interval), autoSize: true });
    this.chart.subscribeCrosshairMove((param) => this.onCrosshair(param));
    this.chart.subscribeClick((param) => onChartClick(this, param));
    // 永久訂閱（每圖格一次）：同步副圖、比較基準、畫線重繪；副圖重建不累積（F1/F15）
    this.chart.timeScale().subscribeVisibleLogicalRangeChange((range) => {
      if (!range) return;
      if (!this.syncing) {
        this.syncing = true;
        for (const s of this.subCharts) {
          try { s.chart.timeScale().setVisibleLogicalRange(range); } catch { /* 副圖已移除 */ }
        }
        this.syncing = false;
      }
      if (this.compareSeries) {
        clearTimeout(this.compareTimer);
        this.compareTimer = setTimeout(() => updateCompareData(this), 120);
      }
      if (this.index === 0) drawDrawings();
    });
    this.replayMask = el.querySelector(".replay-mask");
    this.cellResizeObserver = new ResizeObserver(() => {
      this.capSubpaneHeights();
      if (this.index === 0) drawDrawings();
    });
    this.cellResizeObserver.observe(el);
    if (this.canvas) initDrawingCanvas(this);
  }
  teardownSubCharts() {
    for (const s of this.subCharts) {
      // F1：重建前正確 unsubscribe，不累積 handler
      try { s.chart.timeScale().unsubscribeVisibleLogicalRangeChange(s.subHandler); } catch { /* 已移除 */ }
      if (s.crossHandler) {
        try { s.chart.unsubscribeCrosshairMove(s.crossHandler); } catch { /* 已移除 */ }
      }
      try { s.chart.remove(); } catch { /* 已移除 */ }
    }
    this.subCharts = [];
    this.subEl.innerHTML = "";
  }
  destroy() {
    this.seq++; // 讓進行中的請求過期（B2）
    clearTimeout(this.compareTimer);
    this.teardownSubCharts();
    if (this.resizeObserver) { this.resizeObserver.disconnect(); this.resizeObserver = null; } // F1
    if (this.cellResizeObserver) { this.cellResizeObserver.disconnect(); this.cellResizeObserver = null; }
    try { this.chart.remove(); } catch { /* 已移除 */ }
    this.el.remove();
  }
  displayCandles() {
    if (!this.data) return [];
    let cs = state.chartType === "ha" ? this.data.ha_candles : this.data.candles;
    if (state.replay.active && this.index === 0) cs = cs.slice(0, state.replay.index + 1);
    return cs;
  }
  effectiveBundle() {
    // B4：回放 bundle 與全圖 bundle 分離；回放第一幀/步進 bundle 尚未到（null）
    // 時回空 bundle，絕不畫全圖指標（未來資料）
    if (state.replay.active && this.index === 0) {
      return state.replay.bundle || EMPTY_BUNDLE;
    }
    return this.data?.bundle;
  }
  onCrosshair(param) {
    if (!this.data) return;
    const cs = this.displayCandles();
    let candle = null;
    if (param.time) {
      // F8：依 param.time 對 displayCandles 取 OHLC，不讀 seriesData.value
      candle = cs.find((c) => c.time === param.time) || null;
      if (!candle) {
        for (let i = cs.length - 1; i >= 0; i--) {
          if (cs[i].time <= param.time) { candle = cs[i]; break; }
        }
      }
    }
    this.renderLegend(candle || cs[cs.length - 1]);
    this.syncCrosshair(param.time || null, "main");
  }
  /* 十字線同步：主圖帶動全部副圖、副圖帶動主圖與其他副圖；
     syncingCrosshair 防 setCrosshairPosition 觸發的 handler 遞迴。 */
  syncCrosshair(time, source) {
    if (this.syncingCrosshair) return;
    this.syncingCrosshair = true;
    try {
      if (source !== "main" && this.mainSeries) {
        if (time) {
          const cs = this.displayCandles();
          let candle = null;
          for (let i = cs.length - 1; i >= 0; i--) {
            if (cs[i].time <= time) { candle = cs[i]; break; }
          }
          this.chart.setCrosshairPosition(candle ? candle.close : 0, time, this.mainSeries);
        } else {
          this.chart.clearCrosshairPosition();
        }
      }
      for (const sub of this.subCharts) {
        if (sub === source || !sub.series) continue;
        try {
          if (time) {
            sub.chart.setCrosshairPosition(
              sub.valueAt ? sub.valueAt(time) ?? 0 : 0, time, sub.series);
          } else {
            sub.chart.clearCrosshairPosition();
          }
        } catch { /* 副圖已移除 */ }
      }
    } catch { /* 圖已移除 */ } finally {
      this.syncingCrosshair = false;
    }
  }
  /* 副圖總高上限：主圖至少留 MAIN_MIN_H，不被副圖壓掉；等比縮小顯示高（存檔值不變） */
  capSubpaneHeights() {
    if (!this.el?.clientHeight || !this.subCharts.length) return;
    const desired = this.subCharts.map((s) => subpaneHeightFor(s.name));
    const capped = Pure.capSubpaneHeights(desired, this.el.clientHeight, 0, MAIN_MIN_H);
    this.subCharts.forEach((s, i) => {
      if (s.el) s.el.style.height = `${capped[i]}px`;
    });
  }
  /* 指標副圖：時間軸可視範圍與十字線和主圖同步，高度可拖並保存。
     labelAt(time) 回傳標籤 HTML；setup(sub) 回傳 {series, valueAt} */
  addSubPane(name, labelAt, setup) {
    const wrap = document.createElement("div");
    wrap.className = "subpane";
    wrap.dataset.pane = name;
    wrap.style.height = `${subpaneHeightFor(name)}px`;
    wrap.innerHTML = `<div class="pane-label"></div><div class="subpane-resize"></div>`;
    this.subEl.appendChild(wrap);
    const baseOpts = chartOptions(this.interval, this.axisWidth);
    // 比較線開啟時主圖左軸可見，副圖同步留同寬左軸，繪圖區仍垂直對齊
    const showLeft = compareLeftVisible(this);
    const sub = LC.createChart(wrap, {
      ...baseOpts, autoSize: true,
      layout: { ...baseOpts.layout, attributionLogo: false },
      leftPriceScale: { ...baseOpts.leftPriceScale, visible: showLeft },
      timeScale: { ...baseOpts.timeScale, visible: false },
    });
    const { series, valueAt } = setup(sub) || {};
    const subHandler = (range) => {
      if (this.syncing || !range) return;
      this.syncing = true;
      try { this.chart.timeScale().setVisibleLogicalRange(range); } catch { /* 已移除 */ }
      this.syncing = false;
    };
    sub.timeScale().subscribeVisibleLogicalRangeChange(subHandler);
    const record = { chart: sub, subHandler, crossHandler: null, name, series, valueAt, el: wrap,
      renderLabel: (time) => { wrap.firstElementChild.innerHTML = labelAt(time); } };
    const crossHandler = (param) => {
      if (this.syncingCrosshair) return;
      if (param.time) {
        const cs = this.displayCandles();
        let candle = null;
        for (let i = cs.length - 1; i >= 0; i--) {
          if (cs[i].time <= param.time) { candle = cs[i]; break; }
        }
        if (candle) this.renderLegend(candle);
      }
      this.syncCrosshair(param.time || null, record); // 帶動主圖與其他副圖
    };
    record.crossHandler = crossHandler;
    sub.subscribeCrosshairMove(crossHandler);
    this.subCharts.push(record);
    return sub;
  }
  /* v0.1.4 軸寬實測對齊：量主圖與各副圖左右價格軸實際寬度，
     取最大值設為全部 minimumWidth，K 線與量柱/RSI 橫向對齊。
     只放大不縮小，避免與估寬下限來回震盪。 */
  alignAxisWidths() {
    if (!this.chart) return;
    const widths = [];
    const collect = (chart) => {
      for (const side of ["right", "left"]) {
        try {
          const ps = chart.priceScale(side);
          const w = ps?.width?.();
          if (Number.isFinite(w) && w > 0) widths.push(w);
        } catch { /* 圖已移除 */ }
      }
    };
    collect(this.chart);
    for (const sub of this.subCharts) collect(sub.chart);
    const target = Pure.axisWidthFromMeasured(widths, this.axisWidth);
    // 左軸（比較線）可見時，圖例與副圖標籤讓開軸寬
    this.el.style.setProperty("--axis-l", compareLeftVisible(this) ? `${target}px` : "0px");
    if (target <= this.axisWidth) return;
    this.axisWidth = target;
    const scaleOpts = { minimumWidth: target };
    try {
      this.chart.priceScale("right").applyOptions(scaleOpts);
      this.chart.priceScale("left").applyOptions(scaleOpts);
    } catch { /* 圖已移除 */ }
    for (const sub of this.subCharts) {
      try {
        sub.chart.priceScale("right").applyOptions(scaleOpts);
        sub.chart.priceScale("left").applyOptions(scaleOpts);
      } catch { /* 副圖已移除 */ }
    }
    if (this.index === 0) drawDrawings();
  }
  setVisibleRange(range) {
    if (!range) return;
    this.syncing = true;
    for (const chart of [this.chart, ...this.subCharts.map((s) => s.chart)]) {
      try { chart.timeScale().setVisibleLogicalRange(range); } catch { /* 圖已移除 */ }
    }
    this.syncing = false;
  }
  presetRange(id) {
    const times = this.displayCandles().map((c) => c.time);
    const bars = Pure.barsForRangePreset(id, times, (t) => {
      const p = tzParts(t, "America/New_York");
      return { y: Number(p.y), mo: Number(p.mo), d: Number(p.d) };
    });
    return bars ? Pure.visibleRangeFor(times.length, bars) : null;
  }
  /* 底部區間按鈕：切到對應週期與可見範圍 */
  applyRangePreset(id) {
    const preset = Pure.rangePreset(id);
    if (!preset) return;
    exitReplay();
    this.rangePreset = id;
    if (this.interval !== preset.interval || !this.data) {
      this.interval = preset.interval;
      this.pendingRangePreset = id;
      loadCell(this);
    } else {
      this.setVisibleRange(this.presetRange(id));
      if (this.index === 0) drawDrawings();
    }
    syncToolbar();
  }
  /* 現價軸標籤（漲跌色）；延長時段另加紫色標籤，比照 TradingView */
  updateAxisLabels() {
    if (!this.mainSeries || !this.data) return;
    for (const line of this.axisLines) {
      try { this.mainSeries.removePriceLine(line); } catch { /* 已移除 */ }
    }
    this.axisLines = [];
    const m = this.data.meta;
    const replaying = state.replay.active && this.index === 0;
    const cs = this.displayCandles();
    const last = cs[cs.length - 1];
    if (!last) return;
    const now = livePrice(m);
    const price = replaying ? last.close : (now.price ?? last.close);
    const baseline = replaying
      ? (cs.length > 1 ? cs[cs.length - 2].close : null) : now.prev;
    const chg = baseline ? price - baseline : null;
    const color = chg === null || Math.round(chg * 100) === 0
      ? "#787b86" : chg > 0 ? UP : DOWN;
    const sess = sessionInfo();
    try {
      this.axisLines.push(this.mainSeries.createPriceLine({
        price, color, lineWidth: 1, lineStyle: LC.LineStyle.Dotted,
        axisLabelVisible: true, title: "",
      }));
    } catch { /* 圖已移除 */ }
    if (!replaying && ["pre", "post", "overnight"].includes(sess.kind)) {
      const q = state.quotes.get(m.symbol);
      const ext = q?.pre_price ?? q?.post_price ?? q?.extended_price;
      if (ext !== null && ext !== undefined && ext !== price) {
        try {
          this.axisLines.push(this.mainSeries.createPriceLine({
            price: ext, color: "#9c27b0", lineWidth: 1,
            lineStyle: LC.LineStyle.Dotted, axisLabelVisible: true,
            title: { pre: "Pre", post: "Post", overnight: "Overnight" }[sess.kind],
          }));
        } catch { /* 圖已移除 */ }
      }
    }
  }
  renderLegend(candle) {
    if (!this.data || !candle) { this.legendEl.innerHTML = ""; return; }
    this.legendCandle = candle;
    const m = this.data.meta;
    const cs = this.displayCandles();
    const idx = cs.findIndex((c) => c.time === candle.time);
    const replaying = state.replay.active && this.index === 0;
    // 最後一根（非回放）用現價對昨收；歷史根與回放對前一根
    const live = idx === cs.length - 1 && !replaying;
    const now = livePrice(m);
    const price = live ? (now.price ?? candle.close) : candle.close;
    const baseline = live ? now.prev : idx > 0 ? cs[idx - 1].close : null;
    const chg = baseline ? price - baseline : null;
    const chgPct = baseline ? (chg / baseline) * 100 : null;
    const chgDisp = Pure.changeDisplay(chg);
    const plus = chgDisp.value > 0 ? "+" : "";
    const cls = chgDisp.cls;
    const bundle = !replaying || state.replay.bundleIndex === state.replay.index
      ? this.effectiveBundle() : null;
    const val = (points) => {
      const v = bandValueAt(points, candle.time);
      return v === null ? "—" : fmt(v);
    };
    const vol = this.data.candles.find((c) => c.time === candle.time)?.volume;
    const volRow = state.settings.volume
      ? `<div class="row">Vol<span class="${candle.close >= candle.open ? "up" : "down"}">${fmtVol(vol)}</span></div>` : "";
    const bandRows = (bundle?.bands || []).map((b) =>
      `<div class="row">${esc(b.label)}<span style="color:${BAND_MID}">${val(b.mid)}</span><span
        style="color:${BAND_EDGE}">${val(b.upper)}</span><span style="color:${BAND_EDGE}">${val(b.lower)}</span></div>`).join("");
    const lineRows = (bundle?.overlay || []).map((l, i) =>
      `<div class="row">${esc(l.name.replace(/^(E?MA)(\d+)$/, "$1 $2 close"))}<span
        style="color:${LINE_COLORS[i % LINE_COLORS.length]}">${val(l.points)}</span></div>`).join("");
    const compareRow = this.compareSeries
      ? `<div class="row">${esc(state.compareSymbol)}<span style="color:${COMPARE_COLOR}">${this.compareValue(candle.time)}</span><button
          class="legend-x" data-compare-remove title="移除比較">×</button></div>` : "";
    const sess = sessionInfo();
    const badges = replaying
      ? `<span class="badge replay">Replay</span>`
      : `<span class="badge session-badge kind-${sess.kind}">${esc(sess.label)}</span><span
          class="badge indicative" title="延遲資料，非交易所即時行情">≈ Indicative data</span>`;
    const inList = state.watchlist.includes(m.symbol);
    const bm = inList ? state.bookmarks[m.symbol] : null;
    const flag = inList
      ? `<button class="header-bookmark" data-header-bookmark="${esc(m.symbol)}" title="書籤（點擊切換顏色）"
          ${bm ? `style="background:${BOOKMARK_HEX[bm]}"` : ""}></button>` : "";
    this.legendEl.innerHTML = `
      <div class="title">${symIcon(m.symbol)}<span class="chart-title">${esc(m.name || m.symbol)} · ${INTERVAL_SHORT[this.interval]} · ${esc(Pure.exchangeLabel(m.full_exchange, m.exchange))}</span>
        ${flag}${badges}
        <span class="ohlc">O<span class="${cls}">${fmt(candle.open)}</span> H<span class="${cls}">${fmt(candle.high)}</span>
          L<span class="${cls}">${fmt(candle.low)}</span> C<span class="${cls}">${fmt(candle.close)}</span>
          ${chg === null ? "" : `<span class="${cls}">${plus}${chgDisp.text} (${plus}${Pure.changeDisplay(chgPct, "%").text})</span>`}</span>
      </div>${volRow}${bandRows}${lineRows}${compareRow}`;
    for (const sub of this.subCharts) sub.renderLabel(candle.time);
  }
  compareValue(time) {
    const v = bandValueAt(this.comparePoints, time);
    return v === null ? "—" : `${v > 0 ? "+" : ""}${fmt(v)}%`;
  }
  render(opts = {}) {
    if (!this.data) return;
    this.fitToken++; // 舊 fit 下一幀校正失效，不得覆寫手動縮放/回放範圍
    const keepRange = opts.keepRange ? this.chart.timeScale().getVisibleLogicalRange() : null; // F11
    const bundle = this.effectiveBundle() || {};
    if (this.mainSeries) { this.chart.removeSeries(this.mainSeries); this.mainSeries = null; }
    this.axisLines = [];
    this.overlaySeries.forEach((s) => this.chart.removeSeries(s));
    this.overlaySeries = [];
    if (this.compareSeries) { this.chart.removeSeries(this.compareSeries); this.compareSeries = null; }
    this.comparePoints = [];
    this.compareBaseIndex = null;
    this.teardownSubCharts();
    const candles = this.displayCandles();
    // F2/v0.1.4 軸寬：標籤實際文字寬量測作下限，渲染後再以函式庫
    // priceScale().width() 實測最大值統一主副圖（alignAxisWidths）
    if (candles.length) {
      let hi = -Infinity, lo = Infinity;
      for (const c of candles) {
        if (c.high > hi) hi = c.high;
        if (c.low < lo) lo = c.low;
      }
      const labels = [fmt(hi), fmt(lo), "100.00", "-100.00%"];
      for (const pane of bundle.panes || []) {
        for (const line of pane.lines || []) {
          const last = [...(line.points || [])].reverse()
            .find((pt) => pt.value !== null && pt.value !== undefined);
          if (last) labels.push(fmt(last.value));
        }
        for (const g of pane.guides || []) labels.push(fmt(g));
      }
      const measured = labels.map((l) => measureLabelWidth(l) + 14);
      this.axisWidth = Math.max(
        Pure.axisWidthForLabels(labels),
        Pure.axisWidthFromMeasured(measured, 72));
    }
    // v0.1.2：以容器實際尺寸 resize 再畫，避免版面未定時 autoSize 殘留
    // 小尺寸/舊範圍導致 K 線看不見、右側大片空白
    if (this.chartEl.clientWidth > 0 && this.chartEl.clientHeight > 0) {
      try { this.chart.resize(this.chartEl.clientWidth, this.chartEl.clientHeight); } catch { /* 已移除 */ }
    }
    this.chart.applyOptions({ ...chartOptions(this.interval, this.axisWidth), autoSize: true });
    const times = candles.map((c) => c.time);
    // 成交量疊在主圖底部（比照 TradingView），先建立以保持在 K 線之下
    if (state.settings.volume) {
      const vs = this.chart.addHistogramSeries({
        priceScaleId: "volume", priceFormat: { type: "volume" }, priceLineVisible: false, lastValueVisible: false,
      });
      this.chart.priceScale("volume").applyOptions({ scaleMargins: { top: 0.76, bottom: 0 } });
      const raw = this.data.candles.slice(0, candles.length); // 回放時同步截斷
      vs.setData(raw.map((c) => (Pure.isFiniteNumber(c.volume)
        ? { time: c.time, value: c.volume, color: c.close >= c.open ? "rgba(8,153,129,.5)" : "rgba(242,54,69,.5)" }
        : { time: c.time }))); // 未知量留白，不當 0 畫
      this.overlaySeries.push(vs);
    }
    (bundle.overlay || []).forEach((line, i) => {
      const s = this.chart.addLineSeries({
        color: LINE_COLORS[i % LINE_COLORS.length],
        lineWidth: 1,
        priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false,
      });
      s.setData(alignPoints(line.points, times));
      this.overlaySeries.push(s);
    });

    // v0.1.1 帶狀指標：填色 custom series（background 層，K 線之下）+ 藍上下軌 + 橘中軌
    for (const band of bundle.bands || []) {
      const upperByTime = new Map((band.upper || []).map((p) => [p.time, p.value]));
      const lowerByTime = new Map((band.lower || []).map((p) => [p.time, p.value]));
      const fill = this.chart.addCustomSeries(new BandFillSeries(), {
        priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false,
      });
      fill.setData(times.map((t) => {
        const upper = upperByTime.get(t), lower = lowerByTime.get(t);
        return !Pure.isFiniteNumber(upper) || !Pure.isFiniteNumber(lower)
          ? { time: t } : { time: t, upper, lower };
      }));
      this.overlaySeries.push(fill);
      const edgeOpts = {
        color: BAND_EDGE, lineWidth: 1,
        priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false,
      };
      const upperLine = this.chart.addLineSeries(edgeOpts);
      upperLine.setData(alignPoints(band.upper, times));
      const lowerLine = this.chart.addLineSeries(edgeOpts);
      lowerLine.setData(alignPoints(band.lower, times));
      const midLine = this.chart.addLineSeries({ ...edgeOpts, color: BAND_MID });
      midLine.setData(alignPoints(band.mid, times));
      this.overlaySeries.push(upperLine, lowerLine, midLine);
    }

    const up = UP, down = DOWN;
    if (state.chartType === "line") {
      this.mainSeries = this.chart.addLineSeries({
        color: "#2962ff", lineWidth: 2, priceLineVisible: false, lastValueVisible: false,
      });
      this.mainSeries.setData(candles.map((c) => ({ time: c.time, value: c.close })));
    } else if (state.chartType === "area") {
      this.mainSeries = this.chart.addAreaSeries({
        lineColor: "#2962ff", topColor: "rgba(41,98,255,.35)", bottomColor: "rgba(41,98,255,.02)",
        priceLineVisible: false, lastValueVisible: false,
      });
      this.mainSeries.setData(candles.map((c) => ({ time: c.time, value: c.close })));
    } else {
      this.mainSeries = this.chart.addCandlestickSeries({
        upColor: up, downColor: down, borderUpColor: up, borderDownColor: down,
        wickUpColor: up, wickDownColor: down,
        priceLineVisible: false, lastValueVisible: false, // 軸標籤由 updateAxisLabels 自訂
      });
      this.mainSeries.setData(candles);
    }

    const hasCompare = compareLeftVisible(this);
    this.chart.priceScale("left").applyOptions({ visible: !!hasCompare });
    if (hasCompare) {
      this.compareSeries = this.chart.addLineSeries({
        color: COMPARE_COLOR, lineWidth: 2, priceScaleId: "left",
        priceFormat: { type: "percent" },
      });
    }

    const panes = (bundle.panes || []).filter((p) => state.layout === 1 || p.name === "RSI");
    for (const pane of panes) {
      const label = (time) => esc(pane.name) + pane.lines.map((l, i) => {
        const v = bandValueAt(l.points, time);
        return `<span style="color:${LINE_COLORS[i % LINE_COLORS.length]}">${esc(l.name)} ${v === null ? "—" : fmt(v)}</span>`;
      }).join("");
      this.addSubPane(pane.name, label, (sub) => {
        if (pane.histogram) {
          const hs = sub.addHistogramSeries({ priceLineVisible: false, lastValueVisible: false });
          const byTime = new Map((pane.histogram.points || []).map((p) => [p.time, p]));
          hs.setData(times.map((t) => {
            const p = byTime.get(t);
            return p && p.value !== null && p.value !== undefined
              ? { time: t, value: p.value, color: p.value >= 0 ? "rgba(8,153,129,.6)" : "rgba(242,54,69,.6)" }
              : { time: t };
          }));
        }
        let firstSeries = null;
        pane.lines.forEach((line, i) => {
          const series = sub.addLineSeries({
            color: LINE_COLORS[i % LINE_COLORS.length], lineWidth: 1,
            // 現值已在 pane label 顯示；軸上 lastValue 與 guide 標籤全關，避免 RSI7/14 重疊
            priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false,
          });
          if (!firstSeries) firstSeries = series;
          series.setData(alignPoints(line.points, times)); // F1 whitespace 對齊
          (pane.guides || []).forEach((g) => {
            if (i === 0) series.createPriceLine({
              price: g, color: "#787b86", lineWidth: 1, lineStyle: LC.LineStyle.Dashed,
              axisLabelVisible: false, title: "", // guide 只畫虛線不標籤，避免與現值重疊
            });
          });
        });
        const firstPoints = pane.lines[0]?.points || [];
        return { series: firstSeries, valueAt: (t) => bandValueAt(firstPoints, t) ?? 0 };
      });
    }

    const total = candles.length;
    // v0.1.2 fit：載入/切代號/切週期 fit 最近 140 根+右側 4 根邊距；
    // keepRange 只保留合理範圍（舊週期殘留的未來大片空白自動 refit），
    // 合理範圍內使用者手動縮放不被刷新重置、貼右緣跟隨新根。
    let fitRange = null;
    const presetRange = this.pendingRangePreset ? this.presetRange(this.pendingRangePreset) : null;
    this.pendingRangePreset = null;
    if (presetRange) {
      fitRange = presetRange;
    } else if (opts.range && Pure.isRangeSane(opts.range, Math.max(total, opts.rangeTotal || total),
        { minFrom: opts.rangeMinFrom, maxWidth: opts.rangeMaxWidth })) {
      fitRange = opts.range; // 回放進出保留手動縮放（v0.1.4）
    } else if (keepRange && Pure.isRangeSane(keepRange, total)) {
      const shift = total - (this.lastTotal || total);
      const atRight = keepRange.to >= (this.lastTotal || total) - 1;
      fitRange = atRight && shift > 0
        ? { from: keepRange.from + shift, to: keepRange.to + shift }
        : keepRange;
    } else {
      fitRange = Pure.visibleRangeFor(total);
    }
    this.setVisibleRange(fitRange);
    if (!opts.range && (!keepRange || !Pure.isRangeSane(keepRange, total))) {
      // 版面未定時 autoSize 尺寸未穩，下一幀以實際尺寸再校正一次範圍
      const token = this.fitToken;
      requestAnimationFrame(() => {
        if (token !== this.fitToken || !this.data) return;
        if (this.chartEl.clientWidth > 0 && this.chartEl.clientHeight > 0) {
          try { this.chart.resize(this.chartEl.clientWidth, this.chartEl.clientHeight); } catch { /* 已移除 */ }
        }
        this.setVisibleRange(fitRange);
        if (this.index === 0) drawDrawings();
      });
    }
    this.lastTotal = total;
    this.capSubpaneHeights(); // 副圖總高上限（主圖最小高）
    requestAnimationFrame(() => this.alignAxisWidths()); // 實測軸寬統一
    if (this.compareSeries) updateCompareData(this, true); // F15 依可見範圍基準
    this.renderLegend(candles[candles.length - 1]);
    this.updateAxisLabels();
    if (this.index === 0) requestAnimationFrame(() => drawDrawings());
  }
}

/* F15：比較線以可見範圍起點（最接近的比較 K 線）為基準正規化 */
function updateCompareData(cell, force) {
  if (!cell.compareSeries || !cell.compareData?.candles?.length) return;
  const candles = cell.displayCandles(); // F3 回放中自動截斷
  if (!candles.length) return;
  const range = cell.chart.timeScale().getVisibleLogicalRange();
  let startIdx = range ? Math.max(0, Math.min(candles.length - 1, Math.floor(range.from))) : 0;
  if (!force && cell.compareBaseIndex === startIdx) return;
  cell.compareBaseIndex = startIdx;
  const baseTime = candles[startIdx].time;
  const comp = cell.compareData.candles;
  let nearest = comp[0];
  for (const c of comp) {
    if (Math.abs(c.time - baseTime) < Math.abs(nearest.time - baseTime)) nearest = c;
    if (c.time > baseTime && Math.abs(c.time - baseTime) > Math.abs(nearest.time - baseTime)) break;
  }
  const base = nearest.close;
  cell.compareBaseTime = nearest.time;
  if (!base) return;
  let j = -1;
  const data = candles.map((c) => {
    while (j + 1 < comp.length && comp[j + 1].time <= c.time) j++;
    return j < 0 ? { time: c.time } : { time: c.time, value: (comp[j].close / base - 1) * 100 };
  });
  try { cell.compareSeries.setData(data); } catch (e) {
    softError("比較線繪製失敗", e);
    return;
  }
  cell.comparePoints = data.filter((p) => p.value !== undefined);
  if (cell.legendCandle) cell.renderLegend(cell.legendCandle);
}

/* 自動刷新拿到的資料和畫面上相同（收盤後的常態）就不必重建圖表 */
function sameChartData(a, b) {
  if (!a || !b || a.interval !== b.interval || a.candles.length !== b.candles.length) return false;
  const key = (d) => JSON.stringify([d.meta.symbol, d.meta.price, d.meta.prev_close, d.candles[0], d.candles.slice(-3)]);
  return key(a) === key(b);
}
async function loadCell(cell, opts = {}) {
  // 切代號/交換/載入期間清舊畫線與 draft，不讓舊代號畫線誤導；失敗也保持清除
  if (cell.index === 0 && state.drawingsSymbol !== cell.symbol) {
    clearDrawingsState();
  }
  ensureLogos([cell.symbol]);
  const seq = ++cell.seq; // B2 每圖格 seq
  const symbol = cell.symbol, interval = cell.interval, prePost = state.prePost;
  const settingsSeq = state.seq.settings;
  if (cell.index === state.activeCell) syncToolbar();
  try {
    const data = await invoke("fetch_chart", {
      symbol, interval, prePost, settings: state.settings,
    });
    if (seq !== cell.seq || !state.cells.includes(cell)) return; // 過期丟棄
    refreshResult("圖表自動刷新失敗", null);
    // 抓取期間改過指標設定：自動刷新的舊結果直接捨棄，手動載入則稍後重算
    const staleSettings = settingsSeq !== state.seq.settings;
    if (staleSettings && opts.silent) return;
    const unchanged = opts.silent && sameChartData(cell.data, data);
    const keepRange = !!opts.keepRange && !!cell.data;
    cell.data = data;
    cell.symbol = data.meta.symbol || cell.symbol;
    cell.lastGood = { symbol: cell.symbol, interval };
    cell.el.querySelector(".cell-error")?.remove();
    if (cell.index === 0 && state.compareSymbol) {
      await loadCompare(cell);
      if (seq !== cell.seq) return;
    }
    if (!unchanged || (cell.index === 0 && state.compareSymbol)) cell.render({ keepRange });
    if (cell.index === state.activeCell) {
      if (!state.replay.active) loadDividend(cell.symbol); // 除息卡跟隨作用中代號（回放凍結）
      syncToolbar();
      renderDetail(cell);
      renderWatchlist();
      if (state.replay.active) {
        if (state.replay.rating && state.replay.ratingIndex === state.replay.index) renderTA(state.replay.rating, cell0().symbol, cell0().interval);
      } else if (!state.taInterval) {
        renderTA(data.rating, cell.symbol, cell.interval);
      } else if (!opts.silent || state.taSymbol !== cell.symbol) {
        loadTA({ silent: !!opts.silent });
      }
    }
    if (cell.index === 0 && state.drawingsSymbol !== cell.symbol) await loadDrawings(cell.symbol);
    if (seq !== cell.seq) return;
    if (!opts.silent) saveUiState();
    if (staleSettings) applySettings();
  } catch (e) {
    if (seq !== cell.seq) return;
    if (opts.silent) { // F11 自動刷新失敗不狂跳 toast，狀態列明說（僅作用中格）
      refreshResult("圖表自動刷新失敗", e);
      return;
    }
    // 舊代號的資料不可留著冒充新代號（詳情、提醒預設價都會讀到）
    cell.data = null;
    cell.legendEl.innerHTML = "";
    if (cell.index === state.activeCell) { renderDetail(cell); clearTA(""); }
    let errEl = cell.el.querySelector(".cell-error");
    if (!errEl) {
      errEl = document.createElement("div");
      errEl.className = "cell-error";
      cell.el.appendChild(errEl); // 蓋整個 cell（含副圖），不露舊副圖
    }
    errEl.textContent = `${symbol}：${e}`;
  }
}

async function loadCompare(cell) {
  const seq = ++state.seq.compare; // B2
  const symbol = state.compareSymbol, interval = cell.interval;
  try {
    const data = await invoke("fetch_chart", {
      symbol, interval, prePost: state.prePost, settings: state.settings,
    });
    if (seq !== state.seq.compare || state.compareSymbol !== symbol) return;
    if (!data.candles?.length) throw new Error("查無比較代號 K 線資料");
    cell.compareData = data;
  } catch (e) {
    if (seq !== state.seq.compare) return;
    toast(`比較代號 ${symbol} 載入失敗：${e}`, true); // F16
    if (state.compareSymbol === symbol) state.compareSymbol = null;
    cell.compareData = null;
  }
}

function setActiveCell(i) {
  state.activeCell = i;
  state.cells.forEach((c, j) => c.el.classList.toggle("active", i === j));
  syncToolbar();
  const cell = state.cells[i];
  if (cell) {
    // 切作用中圖格同步除息卡；回放中凍結遮罩，不洩漏目前資料
    if (state.replay.active) freezeDividend();
    else loadDividend(cell.symbol);
  }
  if (cell?.data) {
    renderDetail(cell);
    // F10：TA 跟隨作用中圖格；F3 回放中強制回放 rating
    if (state.replay.active) {
      if (state.replay.rating && state.replay.ratingIndex === state.replay.index) renderTA(state.replay.rating, cell0().symbol, cell0().interval);
    } else if (!state.taInterval) {
      renderTA(cell.data.rating, cell.symbol, cell.interval);
    } else {
      loadTA();
    }
    renderWatchlist();
  }
}

function buildGrid(initialCells) {
  // B2：applyUiState 直接以還原 cells 建格，不先載預設再覆蓋
  exitReplay({ skipRender: true });
  drawingDraft = null; // 重建格清未完成畫線 draft
  clearDrawingsState();
  const prev = initialCells || state.cells.map((c) => ({ symbol: c.symbol, interval: c.interval }));
  state.cells.forEach((c) => c.destroy());
  state.cells = [];
  const grid = $("grid");
  grid.className = `layout-${state.layout}`;
  grid.innerHTML = "";
  const defaults = ["AAPL", "MSFT", "NVDA", "SPY"];
  for (let i = 0; i < state.layout; i++) {
    const saved = prev[i] || {};
    const cell = new Cell(i, saved.symbol || defaults[i], saved.interval || "30m");
    grid.appendChild(cell.el);
    state.cells.push(cell);
  }
  setActiveCell(Math.min(state.activeCell, state.layout - 1));
  applyGridTemplate(); // v0.1.1 多圖比例 + 分隔條
  applyReplayMasks();
  setTool(state.tool);
  state.cells.forEach((c) => loadCell(c));
}

/* 通用拖曳：位移達門檻才算拖曳，避免誤觸點擊/切代號/排序 */
function dragGesture(e, { onStart, onMove, onEnd, onCancel, threshold = 4 }) {
  if (e.button !== undefined && e.button !== 0) return; // 只左鍵拖曳
  const startX = e.clientX, startY = e.clientY;
  let started = false;
  document.body.classList.add("dragging-ui");
  const move = (ev) => {
    if (!started) {
      if (Math.hypot(ev.clientX - startX, ev.clientY - startY) < threshold) return;
      started = true;
      onStart?.(ev);
    }
    onMove?.(ev, ev.clientX - startX, ev.clientY - startY);
  };
  const finish = (ev, cancelled) => {
    document.removeEventListener("pointermove", move);
    document.removeEventListener("pointerup", up);
    document.removeEventListener("pointercancel", cancel);
    document.body.classList.remove("dragging-ui");
    if (!started) return;
    if (cancelled && onCancel) onCancel(ev);
    else onEnd?.(ev);
  };
  const up = (ev) => finish(ev, false);
  const cancel = (ev) => finish(ev, true); // pointercancel 結束拖曳不殘留
  document.addEventListener("pointermove", move);
  document.addEventListener("pointerup", up);
  document.addEventListener("pointercancel", cancel);
}

/* ---------- 多圖比例分隔 ---------- */
function applyGridTemplate() {
  const grid = $("grid");
  if (!grid) return;
  grid.querySelectorAll(".grid-splitter").forEach((el) => el.remove());
  if (state.layout === 1) {
    grid.style.gridTemplateColumns = "1fr";
    grid.style.gridTemplateRows = "1fr";
    return;
  }
  state.gridCols = Pure.sanitizeGridPair(state.gridCols); // 還原/存檔值夾 0.2-0.8
  state.gridRows = Pure.sanitizeGridPair(state.gridRows);
  const [c0, c1] = state.gridCols;
  grid.style.gridTemplateColumns = `${c0}fr ${c1}fr`;
  if (state.layout === 4) {
    const [r0, r1] = state.gridRows;
    grid.style.gridTemplateRows = `${r0}fr ${r1}fr`;
  } else {
    grid.style.gridTemplateRows = "1fr";
  }
  const v = document.createElement("div");
  v.className = "grid-splitter grid-splitter-v";
  v.title = "拖曳調整左右圖格比例，雙擊均分";
  v.style.left = `${(c0 / (c0 + c1)) * 100}%`;
  grid.appendChild(v);
  if (state.layout === 4) {
    const [r0, r1] = state.gridRows;
    const h = document.createElement("div");
    h.className = "grid-splitter grid-splitter-h";
    h.title = "拖曳調整上下圖格比例，雙擊均分";
    h.style.top = `${(r0 / (r0 + r1)) * 100}%`;
    grid.appendChild(h);
  }
  requestAnimationFrame(() => drawDrawings());
}
function initGridSplitters() {
  $("grid").addEventListener("pointerdown", (e) => {
    const splitter = e.target.closest(".grid-splitter");
    if (!splitter) return;
    e.preventDefault();
    const vertical = splitter.classList.contains("grid-splitter-v");
    const rect = $("grid").getBoundingClientRect();
    splitter.classList.add("active");
    dragGesture(e, {
      threshold: 0,
      onMove: (ev) => {
        if (vertical) {
          const f = Math.max(0.2, Math.min(0.8, (ev.clientX - rect.left) / rect.width));
          state.gridCols = [f, 1 - f];
          splitter.style.left = `${f * 100}%`;
          $("grid").style.gridTemplateColumns = `${f}fr ${1 - f}fr`;
        } else {
          const f = Math.max(0.2, Math.min(0.8, (ev.clientY - rect.top) / rect.height));
          state.gridRows = [f, 1 - f];
          splitter.style.top = `${f * 100}%`;
          $("grid").style.gridTemplateRows = `${f}fr ${1 - f}fr`;
        }
        drawDrawings();
      },
      onEnd: () => { applyGridTemplate(); saveUiState(); },
    });
  });
  $("grid").addEventListener("dblclick", (e) => {
    if (!e.target.closest(".grid-splitter")) return;
    state.gridCols = [1, 1];
    state.gridRows = [1, 1];
    applyGridTemplate();
    saveUiState();
  });
}

function applyReplayMasks() {
  state.cells.forEach((c) => {
    if (c.replayMask) {
      c.replayMask.classList.toggle("hidden", !(state.replay.active && c.index > 0));
    }
  });
}
function subpaneHeightFor(name) {
  return Pure.clampNum(state.subpaneHeights[name] || 110, 50, 260);
}

/* ---------- 選單、對話框 ---------- */
let menuAnchor = null;
function closeMenu() { $("menu").classList.add("hidden"); menuAnchor = null; }
/* items：{label, icon, dot, active, onClick, onRemove} | {head} | "-" */
function openMenu(anchor, items) {
  if (menuAnchor === anchor) { closeMenu(); return; }
  const menu = $("menu");
  menu.innerHTML = items.map((it, i) => {
    if (it === "-") return `<div class="sep"></div>`;
    if (it.head) return `<div class="head">${esc(it.head)}</div>`;
    return `<div class="item-wrap" style="display:flex"><button class="item${it.active ? " active" : ""}" data-i="${i}" role="menuitem">
      ${it.icon ? rvIcon(it.icon) : ""}${it.dot ? `<span class="dot" style="background:${it.dot}"></span>` : ""}
      <span class="grow">${esc(it.label)}</span></button>${it.onRemove
        ? `<button class="icon-btn" data-remove="${i}" title="刪除">${rvIcon("close")}</button>` : ""}</div>`;
  }).join("");
  menu.querySelectorAll("[data-i]").forEach((el) => el.addEventListener("click", () => {
    const it = items[Number(el.dataset.i)];
    closeMenu();
    it.onClick();
  }));
  menu.querySelectorAll("[data-remove]").forEach((el) => el.addEventListener("click", () => {
    const it = items[Number(el.dataset.remove)];
    closeMenu();
    it.onRemove();
  }));
  menu.style.width = "auto";
  menu.classList.remove("hidden");
  menuAnchor = anchor;
  const pos = Pure.dropdownPosition({
    anchor: anchor.getBoundingClientRect(), viewportW: window.innerWidth, viewportH: window.innerHeight,
    width: menu.offsetWidth, height: menu.offsetHeight,
  });
  menu.style.left = `${pos.left}px`;
  menu.style.top = `${pos.top}px`;
  menu.style.maxHeight = `${pos.maxHeight}px`;
}
let askResolve = null;
function closeModals() {
  document.querySelectorAll(".modal").forEach((m) => m.classList.add("hidden"));
  state.seq.search++; // 進行中的搜尋過期
  if (askResolve) { askResolve(null); askResolve = null; }
}
function openModal(id) { closeMenu(); closeModals(); $(id).classList.remove("hidden"); }
/* 有 value 為輸入框（回字串），沒有為確認框（回 true）；取消一律回 null */
function ask({ title, value, ok = "確定" }) {
  openModal("ask-dialog");
  const input = $("ask-input");
  $("ask-title").textContent = title;
  $("ask-ok").textContent = ok;
  input.classList.toggle("hidden", value === undefined);
  input.value = value ?? "";
  if (value === undefined) $("ask-ok").focus(); else input.select();
  return new Promise((resolve) => { askResolve = resolve; });
}
function initDialogs() {
  document.addEventListener("pointerdown", (e) => {
    if (menuAnchor && !e.target.closest("#menu") && !menuAnchor.contains(e.target)) closeMenu();
    if (e.target.classList.contains("modal")) closeModals();
  });
  document.querySelectorAll("[data-close], #ask-cancel").forEach((b) => b.addEventListener("click", closeModals));
  const confirm = () => {
    const input = $("ask-input");
    const value = input.classList.contains("hidden") ? true : input.value.trim();
    if (value === "") { input.focus(); return; }
    const resolve = askResolve;
    askResolve = null;
    closeModals();
    resolve?.(value);
  };
  $("ask-ok").addEventListener("click", confirm);
  $("ask-input").addEventListener("keydown", (e) => { if (e.key === "Enter") confirm(); });
  window.addEventListener("resize", closeMenu);
}

/* ---------- 代號搜尋對話框（切換代號／比較／加入清單共用） ---------- */
let searchTimer = null;
let searchPick = null;
let searchHits = { query: "", items: [], index: 0 };
function openSearch(title, onPick) {
  openModal("search-dialog");
  searchPick = onPick;
  searchHits = { query: "", items: [], index: 0 };
  $("search-title").textContent = title;
  $("search-results").innerHTML = "";
  $("search-input").value = "";
  $("search-input").focus();
}
function pickSearch(symbol) {
  const sym = validateSymbol(symbol);
  if (!sym) return;
  const pick = searchPick;
  closeModals();
  pick?.(sym);
}
function renderSearchHits() {
  $("search-results").innerHTML = searchHits.items.map((h, i) => `
    <button class="search-hit${i === searchHits.index ? " active" : ""}" data-symbol="${esc(h.symbol)}">
      ${symIcon(h.symbol)}<b>${esc(h.symbol)}</b><span class="name">${esc(h.name)}</span>
      <span class="muted">${esc(h.quote_type.toLowerCase())} · ${esc(Pure.exchangeLabel("", h.exchange))}</span></button>`).join("");
}
function initSearch() {
  const input = $("search-input"), box = $("search-results");
  const run = async (q) => {
    const seq = ++state.seq.search;
    try {
      const items = await invoke("search_symbols", { query: q });
      if (seq !== state.seq.search) return;
      searchHits = { query: q, items, index: 0 };
      if (items.length) renderSearchHits();
      else box.innerHTML = `<div class="muted">找不到符合的美股代號</div>`;
      ensureLogos(items.map((h) => h.symbol));
    } catch (e) {
      if (seq === state.seq.search) box.innerHTML = `<div class="muted">搜尋失敗：${esc(e)}</div>`;
    }
  };
  input.addEventListener("input", () => {
    clearTimeout(searchTimer);
    state.seq.search++;
    const q = input.value.trim();
    if (!q) { searchHits = { query: "", items: [], index: 0 }; box.innerHTML = ""; return; }
    searchTimer = setTimeout(() => run(q), 250);
  });
  input.addEventListener("keydown", (e) => {
    const n = searchHits.items.length;
    if (n && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      e.preventDefault();
      searchHits.index = (searchHits.index + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
      renderSearchHits();
      box.querySelector(".active")?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter") {
      const q = input.value.trim();
      if (!q) return;
      const typed = (SYMBOL_ALIASES[q.toUpperCase()] || q).toUpperCase();
      // 結果屬於目前輸入時：手動選取優先，其次代號完全相符，再來第一筆
      const { items, index } = searchHits;
      const fresh = searchHits.query === q && items.length;
      const exact = fresh && items.find((h) => h.symbol === typed);
      pickSearch(!fresh ? typed : index > 0 ? items[index].symbol : (exact || items[0]).symbol);
    }
  });
  box.addEventListener("click", (e) => {
    const hit = e.target.closest(".search-hit");
    if (hit) pickSearch(hit.dataset.symbol);
  });
}
/* 作用中圖格切換代號 */
function changeSymbol(symbol) {
  exitReplay({ skipRender: true });
  const cell = state.cells[state.activeCell];
  cell.symbol = symbol;
  loadCell(cell);
}
function changeInterval(interval) {
  exitReplay({ skipRender: true });
  const cell = state.cells[state.activeCell];
  cell.interval = interval;
  cell.rangePreset = null;
  cell.pendingRangePreset = null;
  syncToolbar();
  loadCell(cell);
}

/* ---------- v0.1.1 多份 Watch List + 新增代號 ---------- */
function activeList() {
  return state.watchlists.find((l) => l.id === state.activeListId) || state.watchlists[0] || null;
}
function syncActiveWatchlist() {
  const list = activeList();
  state.activeListId = list?.id ?? null;
  state.watchlist = list ? [...list.symbols] : [];
  state.bookmarks = { ...(list?.bookmarks || {}) };
  $("wl-title-text").textContent = list?.name || "Watchlist";
}
async function loadWatchlists(preferredId) {
  state.watchlists = await invoke("watchlists_list");
  if (preferredId && state.watchlists.some((l) => l.id === preferredId)) {
    state.activeListId = preferredId;
  }
  syncActiveWatchlist();
}

function highlightWatchlistRow(symbol) {
  state.highlightSymbol = symbol; // 狀態保存：renderWatchlist 重繪不洗掉高亮
  clearTimeout(state.highlightTimer);
  state.highlightTimer = setTimeout(() => {
    state.highlightSymbol = null;
    renderWatchlist();
  }, 2500);
  renderWatchlist();
  const tr = document.querySelector(`#watchlist tbody tr[data-symbol="${CSS.escape(symbol)}"]`);
  tr?.scrollIntoView({ block: "nearest" });
}
async function addToWatchlist(rawSymbol) {
  const sym = validateSymbol(rawSymbol);
  if (!sym) return false;
  const list = activeList();
  if (!list) { toast("尚無 Watch List，請先新增一份清單", true); return false; }
  const listId = list.id; // 綁定目標清單，await 期間切清單不寫錯份
  if (list.symbols.includes(sym)) {
    toast(`${sym} 已在「${list.name}」清單中`);
    if (state.activeListId === listId) highlightWatchlistRow(sym);
    return false;
  }
  const flightKey = `${listId}:${sym}`;
  if (state.addingSymbols.has(flightKey)) {
    toast(`${sym} 加入「${list.name}」處理中，請勿重複送出`);
    return false;
  }
  state.addingSymbols.add(flightKey);
  try {
    // 先驗證存在（別名已正規化，如 VIX -> ^VIX）
    const { quotes } = await invoke("fetch_quotes", { symbols: [sym] });
    const q = quotes.find((x) => x.symbol === sym) || quotes[0];
    if (!q || q.error || q.price === null || q.price === undefined) {
      toast(`查無 ${sym} 報價，未加入 Watchlist（代號可能不存在或已下市）`, true);
      return false;
    }
    state.quotes.set(q.symbol, q);
    const symbols = await invoke("watchlist_add_to", { listId, symbol: sym });
    const target = state.watchlists.find((l) => l.id === listId);
    if (target) { target.symbols = symbols; target.bookmarks = target.bookmarks || {}; }
    syncActiveWatchlist(); // 以目前作用中清單重建，不把舊清單 symbols 寫進新清單
    renderWatchlist();
    if (state.activeListId === listId) highlightWatchlistRow(sym);
    ensureLogos([sym]);
    refreshQuotes({ silent: true });
    toast(`已加入「${target?.name || list.name}」：${sym}`);
    return true;
  } catch (e) {
    toast(`新增代號失敗：${e}`, true);
    return false;
  } finally {
    state.addingSymbols.delete(flightKey);
  }
}
async function watchlistAction(run) {
  try {
    await run();
    renderWatchlist();
    ensureLogos(state.watchlist);
    refreshQuotes({ silent: true });
    saveUiState();
  } catch (e) { toast(`清單操作失敗：${e}`, true); }
}
function initWatchlistUi() {
  $("wl-title").addEventListener("click", () => openMenu($("wl-title"), [
    ...state.watchlists.map((l) => ({
      label: l.name, active: l.id === state.activeListId,
      onClick: () => watchlistAction(() => { state.activeListId = l.id; syncActiveWatchlist(); }),
    })),
    "-",
    {
      label: "建立新清單…", icon: "plus",
      onClick: async () => {
        const name = await ask({ title: "建立新清單", value: "", ok: "建立" });
        if (name) await watchlistAction(async () => {
          await loadWatchlists((await invoke("watchlist_create", { name })).id);
        });
      },
    },
  ]));
  $("wl-more").addEventListener("click", () => {
    const list = activeList(); // 對話框期間切清單，仍作用於當時這份
    if (!list) return;
    const filter = (value, label, dot) => ({
      label, dot, active: state.bookmarkFilter === value,
      onClick: () => { state.bookmarkFilter = value; renderWatchlist(); },
    });
    openMenu($("wl-more"), [
      {
        label: "重新命名…",
        onClick: async () => {
          const name = await ask({ title: "重新命名清單", value: list.name });
          if (name) await watchlistAction(async () => {
            await invoke("watchlist_rename", { id: list.id, name });
            await loadWatchlists(state.activeListId);
          });
        },
      },
      {
        label: "刪除清單…",
        onClick: async () => {
          if (state.watchlists.length <= 1) { toast("至少要保留一份清單", true); return; }
          if (!await ask({ title: `刪除「${list.name}」與其中 ${list.symbols.length} 檔代號？`, ok: "刪除" })) return;
          await watchlistAction(async () => {
            await invoke("watchlist_delete_list", { id: list.id });
            if (state.activeListId === list.id) state.activeListId = null;
            await loadWatchlists(state.activeListId);
          });
        },
      },
      {
        label: "顯示成交量", active: state.showVol, icon: state.showVol ? "check" : null,
        onClick: () => {
          state.showVol = !state.showVol;
          if (!state.showVol && state.sortKey === "volume") state.sortKey = null; // 欄位隱藏就不再依它排序
          renderWatchlist();
          saveUiState();
        },
      },
      "-", { head: "書籤篩選" },
      filter("all", "全部"),
      ...Object.keys(BOOKMARK_HEX).map((k) => filter(k, `${BOOKMARK_LABEL[k]}色`, BOOKMARK_HEX[k])),
      filter("none", "無書籤"),
    ]);
  });
  $("wl-add-btn").addEventListener("click", () => openSearch("新增代號", addToWatchlist));
  document.querySelectorAll("#watchlist th[data-sort]").forEach((th) => {
    th.addEventListener("click", () => {
      const next = Pure.nextSortState({ sortKey: state.sortKey, sortAsc: state.sortAsc }, th.dataset.sort);
      state.sortKey = next.sortKey; state.sortAsc = next.sortAsc;
      renderWatchlist();
    });
  });
}

/* ---------- 股利 ---------- */
function freezeDividend() {
  // 回放中除息卡凍結遮罩（殖利率含現價，不洩漏目前資料）；退出回放重載
  state.seq.dividend++;
  state.dividendSymbol = null;
  state.dividendInfo = null;
  $("dividend-body").innerHTML =
    `<div class="muted">回放中，退出後恢復</div>`;
}
async function loadDividend(symbol, opts = {}) {
  if (!symbol) return;
  if (state.replay.active) { freezeDividend(); return; }
  if (!opts.force && state.dividendSymbol === symbol) return; // 同代號不重載防閃爍/防重複請求
  state.dividendSymbol = symbol;
  const seq = ++state.seq.dividend;
  $("dividend-body").textContent = "載入中…";
  try {
    const info = await invoke("fetch_dividend", { symbol });
    if (seq !== state.seq.dividend || state.replay.active) return;
    state.dividendInfo = info;
    renderDividend(info);
  } catch (e) {
    if (seq !== state.seq.dividend) return;
    state.dividendSymbol = null; // 失敗允許下次重試
    state.dividendInfo = null;
    // 抓取失敗與無配息分開明示
    $("dividend-body").innerHTML =
      `<div>${esc(symbol)} 除息資訊抓取失敗：${esc(e)}</div>`;
  }
}
function renderDividend(info) {
  const el = $("dividend-body");
  if (!info.has_dividend) {
    el.innerHTML = `<div class="muted">近 5 年無配息紀錄</div>${info.note ? `<div class="muted">${esc(info.note)}</div>` : ""}`;
    return;
  }
  const price = state.quotes.get(info.symbol)?.price
    ?? state.cells[state.activeCell]?.data?.meta?.price;
  const yieldPct = price && info.trailing_12m > 0
    ? (info.trailing_12m / price) * 100 : info.yield_pct;
  const rows = [
    ["最近除息日", info.last_date ? fmtDateET(info.last_date) : "未填寫"],
    ["每股配息", info.last_amount !== null && info.last_amount !== undefined
      ? `${esc(info.currency || "未填寫")} ${fmt(info.last_amount)}` : "未填寫"],
    ["配息頻率", esc(info.frequency)],
    ["近 12 個月合計", `${esc(info.currency || "未填寫")} ${fmt(info.trailing_12m)}`],
    ["殖利率", yieldPct !== null && yieldPct !== undefined
      ? `${fmt(yieldPct)}%` : "未填寫"],
    ["下次除息（預估）", info.next_estimated_date
      ? fmtDateET(info.next_estimated_date)
      : "未填寫"],
    ["發放日", "未填寫"],
  ];
  el.classList.remove("muted");
  el.innerHTML = `<table class="kv">${rows.map(([k, v]) =>
      `<tr><td>${esc(k)}</td><td>${v}</td></tr>`).join("")}</table>
    ${info.note ? `<div class="muted">${esc(info.note)}</div>` : ""}`;
}

/* ---------- Watchlist ---------- */
async function refreshQuotes(opts = {}) {
  // 目前圖表、提醒、Watchlist；即時來源每輪有上限，依此順序優先
  const symbols = [...new Set([
    ...state.cells.filter((c) => c.data).map((c) => c.symbol),
    ...state.alerts.filter((a) => a.active).map((a) => a.symbol),
    ...state.watchlist,
  ])];
  if (!symbols.length) { renderWatchlist(); return; }
  const seq = ++state.seq.quotes; // B2
  try {
    const { quotes, notice } = await invoke("fetch_quotes", { symbols });
    if (seq !== state.seq.quotes) return;
    refreshResult("報價自動刷新失敗", null);
    state.quotesFailed = false;
    state.quoteNotice = notice || "";
    if (notice?.includes("失效")) softError("即時報價", notice); // 額度問題會自行恢復，只寫在來源提示
    for (const q of quotes) {
      // 這輪退回 Yahoo 而拿到較舊的價格時保留原價，避免價格倒退、誤觸提醒
      const old = state.quotes.get(q.symbol);
      if (old?.price && !q.error && old.market_time > q.market_time) continue;
      state.quotes.set(q.symbol, q);
      // v0.1.1：回放中不更新提醒基準，穿越不被消耗，退出回放首次刷新仍觸發
      if (!state.replay.active) {
        checkAlerts(q); // 內含首次基準判斷
        if (q.price !== null && q.price !== undefined) state.prevPrices.set(q.symbol, q.price);
      }
    }
    ensureLogos(state.watchlist);
    renderWatchlist();
    const active = state.cells[state.activeCell];
    if (active?.data && !state.replay.active) {
      active.renderLegend(active.legendCandle || active.displayCandles().at(-1));
      active.updateAxisLabels();
      renderDetail(active);
    }
  } catch (e) {
    if (seq !== state.seq.quotes) return;
    state.quotesFailed = true;
    renderWatchlist();
    if (opts.silent) refreshResult("報價自動刷新失敗", e);
    else toast(`報價刷新失敗：${e}`, true);
  }
}

/* 目前清單的報價來源：固定顯示在 Watchlist 標題列 */
function quoteSource() {
  const quotes = state.watchlist.map((s) => state.quotes.get(s)).filter((q) => q?.price && !q.error);
  const live = quotes.filter((q) => q.realtime).length;
  if (!quotes.length) return { live, text: "" };
  if (!live) return { live, text: "Yahoo 延遲" };
  return { live, text: live === quotes.length ? "Finnhub 即時" : `Finnhub ${live}／Yahoo ${quotes.length - live}` };
}
function renderQuoteSource() {
  const { live, text } = quoteSource();
  $("wl-source").textContent = text;
  $("wl-source").classList.toggle("live", live > 0);
  $("wl-source").title = state.quoteNotice || "報價來源（點擊設定）";
}

/* v0.1.6 Watchlist 拖曳重排狀態（整列拖曳，邊緣自動捲動） */
let wlDrag = null; // {symbol, startY, active, targetIdx, before, lastY, raf, warned}
let wlSuppressClickUntil = 0;

function updateWlSortUi() {
  const labels = { symbol: "Symbol", price: "Last", change: "Chg", change_pct: "Chg%", volume: "Vol" };
  document.querySelectorAll("#watchlist th[data-sort]").forEach((th) => {
    const key = th.dataset.sort;
    th.textContent = labels[key] + (state.sortKey === key ? (state.sortAsc ? " ▲" : " ▼") : "");
    th.title = state.sortKey === key
      ? "再點切換升/降冪，第三次回手動順序"
      : "點表頭排序（暫時），再點兩次回手動順序";
  });
}
function attachWlDrag(tbody, visibleSymbols) {
  tbody.querySelectorAll("tr[data-symbol]").forEach((tr) => {
    tr.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || e.target.closest("button")) return;
      wlDrag = { symbol: tr.dataset.symbol, startY: e.clientY, active: false,
        targetIdx: visibleSymbols.indexOf(tr.dataset.symbol), before: true,
        lastY: e.clientY, raf: null, warned: false, listId: state.activeListId };
      const onMove = (ev) => {
        if (!wlDrag) return;
        wlDrag.lastY = ev.clientY;
        if (!wlDrag.active && Math.abs(ev.clientY - wlDrag.startY) > 5) {
          if (state.sortKey) {
            if (!wlDrag.warned) { toast("排序中不可拖曳重排，先點表頭回手動順序"); wlDrag.warned = true; }
            return;
          }
          wlDrag.active = true;
          document.body.classList.add("dragging-ui");
          const row = tbody.querySelector(`tr[data-symbol="${CSS.escape(wlDrag.symbol)}"]`);
          row?.classList.add("wl-dragging");
          const tick = () => { // 邊緣自動捲動
            if (!wlDrag?.active) return;
            const el = $("wl-scroll");
            const rect = el.getBoundingClientRect();
            const delta = Pure.edgeScrollDelta(wlDrag.lastY, rect.top, rect.bottom);
            if (delta) el.scrollTop += delta;
            wlDrag.raf = requestAnimationFrame(tick);
          };
          tick();
        }
        if (!wlDrag.active) return;
        ev.preventDefault();
        const rows = [...tbody.querySelectorAll("tr[data-symbol]")];
        let idx = rows.length - 1, before = false;
        for (let i = 0; i < rows.length; i++) {
          const r = rows[i].getBoundingClientRect();
          if (ev.clientY < r.top + r.height / 2) { idx = i; before = true; break; }
          if (ev.clientY < r.bottom) { idx = i; before = false; break; }
        }
        wlDrag.targetIdx = idx; wlDrag.before = before;
        rows.forEach((r, i) => {
          r.classList.toggle("wl-drop-before", i === idx && before);
          r.classList.toggle("wl-drop-after", i === idx && !before);
        });
      };
      const onUp = async () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onUp);
        const drag = wlDrag; wlDrag = null;
        document.body.classList.remove("dragging-ui");
        if (!drag?.active) return;
        cancelAnimationFrame(drag.raf);
        wlSuppressClickUntil = Date.now() + 300; // 拖曳放開不觸發切代號
        const from = visibleSymbols.indexOf(drag.symbol);
        const newVisible = Pure.moveVisible(visibleSymbols, from, drag.targetIdx, drag.before);
        const newFull = Pure.reorderVisible(state.watchlist, newVisible);
        if (newFull.join() === state.watchlist.join()) { renderWatchlist(); return; }
        const oldFull = state.watchlist;
        state.watchlist = newFull;
        const list = state.watchlists.find((l) => l.id === drag.listId);
        if (list) list.symbols = [...newFull];
        renderWatchlist();
        try {
          const saved = await invoke("watchlist_reorder", { listId: drag.listId, symbols: newFull });
          if (list) list.symbols = saved;
          if (state.activeListId === drag.listId) { state.watchlist = [...saved]; renderWatchlist(); }
        } catch (err) { // 失敗還原綁清單 id：期間切清單不寫錯目前畫面
          if (list) list.symbols = [...oldFull];
          if (state.activeListId === drag.listId) state.watchlist = [...oldFull];
          renderWatchlist();
          toast(`順序儲存失敗，已還原：${err}`, true);
        }
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onUp);
    });
  });
}

/* 書籤循環（Watchlist 列與圖表標頭旗標共用，同步顯示）；
   樂觀更新、失敗還原皆綁清單 id，期間切清單不寫錯目前畫面。 */
async function cycleBookmark(listId, sym) {
  const target = state.watchlists.find((l) => l.id === listId);
  if (!target || !target.symbols.includes(sym)) return;
  target.bookmarks = target.bookmarks || {};
  const old = target.bookmarks[sym] || null;
  const next = Pure.nextBookmark(old);
  if (next) target.bookmarks[sym] = next; else delete target.bookmarks[sym];
  if (state.activeListId === listId) state.bookmarks = { ...target.bookmarks };
  renderWatchlist();
  const active = state.cells[state.activeCell];
  if (active?.data) active.renderLegend(active.legendCandle || active.displayCandles().at(-1));
  try {
    const saved = await invoke("watchlist_set_bookmark",
      { listId, symbol: sym, color: next || "none" });
    target.bookmarks = saved;
    if (state.activeListId === listId) state.bookmarks = { ...saved };
  } catch (e) {
    if (old) target.bookmarks[sym] = old; else delete target.bookmarks[sym];
    if (state.activeListId === listId) state.bookmarks = { ...target.bookmarks };
    toast(`書籤儲存失敗，已還原：${e}`, true);
  }
  renderWatchlist();
  const cell = state.cells[state.activeCell];
  if (cell?.data) cell.renderLegend(cell.legendCandle || cell.displayCandles().at(-1));
}

function renderWatchlist() {
  if (wlDrag?.active) return; // 拖曳中刷新不重繪，保住拖曳列與落點
  $("watchlist").classList.toggle("with-vol", state.showVol);
  updateWlSortUi();
  renderQuoteSource();
  const tbody = document.querySelector("#watchlist tbody");
  let rows = state.watchlist.map((s) => state.quotes.get(s) || { symbol: s, error: state.quotesFailed ? "報價讀取失敗" : "載入中" });
  if (state.bookmarkFilter !== "all") {
    rows = rows.filter((q) => state.bookmarkFilter === "none"
      ? !state.bookmarks[q.symbol]
      : state.bookmarks[q.symbol] === state.bookmarkFilter);
  }
  if (state.sortKey) {
    rows = [...rows].sort((a, b) => {
      const va = a[state.sortKey], vb = b[state.sortKey];
      const badA = va === null || va === undefined || (typeof va === "number" && Number.isNaN(va));
      const badB = vb === null || vb === undefined || (typeof vb === "number" && Number.isNaN(vb));
      if (badA && badB) return 0;
      if (badA) return 1; // null/NaN 升降皆墊底
      if (badB) return -1;
      const cmp = typeof va === "string" ? va.localeCompare(vb) : va - vb;
      return state.sortAsc ? cmp : -cmp;
    });
  }
  const activeSymbol = state.cells[state.activeCell]?.symbol;
  if (!rows.length) {
    tbody.innerHTML = `<tr><td colspan="5" class="muted">${state.watchlist.length
      ? "此書籤篩選下沒有代號"
      : "清單尚無代號，按 + 新增"}</td></tr>`;
    return;
  }
  tbody.innerHTML = rows.map((q) => {
    const bm = state.bookmarks[q.symbol] || null;
    const bmTitle = bm
      ? `書籤：${BOOKMARK_LABEL[bm]}色（點擊循環切換：紅→藍→綠→黃→紫→無）`
      : "無書籤（點擊加上紅色書籤，再點循環切換顏色）";
    const hasQuote = !q.error && q.price !== null && q.price !== undefined;
    const head = `<td class="wl-sym"><button class="wl-bookmark${bm ? " on" : ""}" data-bookmark="${esc(q.symbol)}"
        title="${esc(bmTitle)}" ${bm ? `style="background:${BOOKMARK_HEX[bm]}"` : ""}></button>${symIcon(q.symbol)}<span class="wl-sym-name">${esc(q.symbol)}</span>${hasQuote && !q.realtime ? `<span class="wl-delay-dot" title="延遲資料（非即時行情）"></span>` : ""}</td>`;
    const del = `<button class="wl-del" data-del="${esc(q.symbol)}" title="從清單移除 ${esc(q.symbol)}">×</button>`;
    const sel = [q.symbol === activeSymbol ? "selected" : "",
      q.symbol === state.highlightSymbol ? "wl-highlight" : ""].filter(Boolean).join(" ");
    if (state.replay.active) { // 回放遮罩/凍結
      return `<tr data-symbol="${esc(q.symbol)}" class="${sel}">${head}
        <td colspan="${state.showVol ? 4 : 3}" class="muted">—${del}</td></tr>`;
    }
    if (q.error || q.price === null || q.price === undefined) {
      return `<tr data-symbol="${esc(q.symbol)}" class="${sel}">${head}
        <td colspan="${state.showVol ? 4 : 3}" class="muted">${esc(q.error || "查無報價")}${del}</td></tr>`;
    }
    const chgDisp = Pure.changeDisplay(q.change);
    const chgPctDisp = Pure.changeDisplay(q.change_pct, "%");
    return `<tr data-symbol="${esc(q.symbol)}" class="${sel}">${head}
      <td>${fmt(q.price)}</td>
      <td class="${chgDisp.cls}">${chgDisp.text}</td>
      <td class="wl-pct ${chgPctDisp.cls}">${chgPctDisp.text}${state.showVol ? "" : del}</td>
      <td class="wl-vol">${Pure.isFiniteNumber(q.volume) ? fmtVol(q.volume) : "—"}${state.showVol ? del : ""}</td></tr>`;
  }).join("");
  const visibleSymbols = rows.map((q) => q.symbol);
  tbody.querySelectorAll("tr[data-symbol]").forEach((tr) => {
    tr.addEventListener("click", (e) => {
      if (Date.now() < wlSuppressClickUntil) return;
      if (e.target.closest("button")) return;
      changeSymbol(tr.dataset.symbol);
      renderWatchlist();
    });
  });
  attachWlDrag(tbody, visibleSymbols);
  tbody.querySelectorAll("[data-del]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const listId = state.activeListId; // 綁定點擊當下清單，await 後不寫進新清單
      const symbol = btn.dataset.del;
      try {
        const symbols = await invoke("watchlist_remove_from", { listId, symbol });
        const target = state.watchlists.find((l) => l.id === listId);
        if (target) { target.symbols = symbols; if (target.bookmarks) delete target.bookmarks[symbol]; }
        syncActiveWatchlist(); // 以目前作用中清單重建 state.watchlist/bookmarks
        renderWatchlist();
        toast(`已移除 Watchlist：${symbol}`);
      } catch (e) { toast(`Watchlist 刪除失敗：${e}`, true); }
    });
  });
  tbody.querySelectorAll("[data-bookmark]").forEach((btn) => {
    btn.addEventListener("click", () => cycleBookmark(state.activeListId, btn.dataset.bookmark));
  });
}

/* ---------- 詳情（F14 統一基準、F3 回放凍結） ---------- */
/* 區間條位置在 ui/pure.js（rangeInfo/rangePosition，含 NaN/Infinity/high<low/超出） */
function rangeBarHtml(label, price, low, high) {
  const info = rangeInfo(price, low, high);
  if (!info.valid) {
    return `<div class="range-row"><div class="range-labels">
      <span>未填寫</span><span class="range-name">${esc(label)}</span><span>未填寫</span></div></div>`;
  }
  const outside = info.outside === "above"
    ? ` <span class="range-outside">超出區間 ▲ 高於上限</span>`
    : info.outside === "below"
      ? ` <span class="range-outside">超出區間 ▼ 低於下限</span>` : "";
  return `<div class="range-row">
    <div class="range-labels"><span>${fmt(low)}</span>
      <span class="range-name">${esc(label)}${outside}</span><span>${fmt(high)}</span></div>
    <div class="range-track">
      <div class="range-fill" style="width:${info.pct}%"></div>
      <div class="range-marker" style="left:clamp(6px, ${info.pct}%, calc(100% - 6px))"></div>
    </div></div>`;
}
function renderDetail(cell) {
  const replaying = state.replay.active;
  const symbol = cell.data?.meta.symbol || cell.symbol;
  $("detail-icon").innerHTML = symIcon(symbol);
  $("detail-name").textContent = symbol;
  $("detail-sub").textContent = cell.data?.meta.name || "";
  const set = (chips, price, updated, ranges, rows) => {
    $("detail-chips").innerHTML = chips;
    $("detail-price").innerHTML = price;
    $("detail-updated").textContent = updated;
    $("detail-ranges").innerHTML = ranges;
    $("detail-table").innerHTML = rows.map(([k, v]) => `<tr><td>${esc(k)}</td><td>${esc(v)}</td></tr>`).join("");
  };
  if (!cell.data || (replaying && cell.index !== 0)) {
    set("", "", replaying ? "回放中，退出後恢復" : "", "", []);
    return;
  }
  const m = cell.data.meta;
  const cs = cell.displayCandles();
  const last = cs.at(-1);
  const now = livePrice(m);
  const price = replaying ? last?.close : now.price;
  const prev = replaying ? cs.at(-2)?.close : now.prev;
  const chg = Pure.isFiniteNumber(price) && prev ? price - prev : null;
  const d = Pure.changeDisplay(chg);
  const plus = d.value > 0 ? "+" : "";
  const priceHtml = `<b>${fmt(price)}</b> ${esc(m.currency)}` + (chg === null ? ""
    : `<span class="chg ${d.cls}">${plus}${d.text} ${plus}${Pure.changeDisplay((chg / prev) * 100, "%").text}</span>`);
  const sess = sessionInfo();
  const chips = `<span class="badge">${esc(Pure.exchangeLabel(m.full_exchange, m.exchange))}</span>`
    + (replaying ? `<span class="badge replay">Replay</span>`
      : `<span class="badge session-badge kind-${sess.kind}">${esc(sess.label)}</span>`);
  if (replaying) { // 只顯示回放當根，不洩漏目前資料
    set(chips, priceHtml, fmtTime(last?.time), "", [["成交量", fmtVol(last?.volume)], ["前一根收盤", fmt(prev)]]);
    return;
  }
  set(chips, priceHtml, `最後更新 ${fmtTimeTaipei(now.time)}（${now.realtime ? "Finnhub 即時" : "Yahoo 延遲"}）`,
    rangeBarHtml("Day's range", price, m.day_low, m.day_high)
      + rangeBarHtml("52wk range", price, m.week52_low, m.week52_high),
    [["成交量", fmtVol(m.volume)],
      ["昨收", Pure.isFiniteNumber(prev) ? fmt(prev) : m.prev_close_error || "未填寫"]]);
}

/* ---------- 技術分析面板 ---------- */
const TA_PERIODS = ["1m", "5m", "15m", "30m", "60m", "4h", "1d", "1wk", "1mo"];
function renderTaPeriods() {
  const follow = !state.taInterval; // F10 跟隨主圖
  $("ta-periods").innerHTML =
    `<button data-ta-follow="1" class="${follow ? "active" : ""}">圖表</button>` +
    TA_PERIODS.map((p) =>
      `<button data-ta-period="${p}" class="${state.taInterval === p ? "active" : ""}">${INTERVAL_SHORT[p]}</button>`).join("");
  $("ta-periods").querySelectorAll("button").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (state.replay.active) { // F3：回放中不載目前資料
        toast("回放中：技術分析固定顯示回放時點評級，退出回放後可切換面板週期");
        return;
      }
      if (btn.dataset.taFollow) {
        state.taInterval = null;
        renderTaPeriods();
        const cell = state.cells[state.activeCell];
        if (cell?.data) renderTA(cell.data.rating, cell.symbol, cell.interval);
        else loadTA();
      } else {
        state.taInterval = btn.dataset.taPeriod;
        renderTaPeriods();
        loadTA();
      }
    });
  });
}

async function loadTA(opts = {}) {
  if (state.replay.active) { // F3 強制回放 rating
    if (state.replay.rating && state.replay.ratingIndex === state.replay.index) renderTA(state.replay.rating, cell0().symbol, cell0().interval);
    return;
  }
  const cell = state.cells[state.activeCell];
  if (!cell) return;
  const symbol = cell.symbol; // B2 await 前捕捉
  const interval = state.taInterval || cell.interval;
  const seq = ++state.seq.ta;
  try {
    const data = await invoke("fetch_chart", {
      symbol, interval, prePost: state.prePost, settings: state.settings,
    });
    if (seq !== state.seq.ta) return;
    refreshResult("技術分析自動刷新失敗", null);
    if (state.cells[state.activeCell]?.symbol !== symbol) return;
    if ((state.taInterval || state.cells[state.activeCell]?.interval) !== interval) return;
    renderTA(data.rating, symbol, interval, { fromLoadTA: true });
  } catch (e) {
    if (seq !== state.seq.ta) return;
    $("ta-note").textContent = `技術分析載入失敗（${symbol} ${INTERVAL_LABEL[interval]}）：${e}`;
    if (!opts.silent) toast(`技術分析載入失敗：${e}`, true);
    else refreshResult("技術分析自動刷新失敗", e);
  }
}

function gaugeSvg(score) {
  const colors = ["#f23645", "#f77c80", "#8c8c8c", "#5b9cf6", "#2962ff"];
  const cx = 50, cy = 48, r = 38;
  const insufficient = score === null || score === undefined || Number.isNaN(score);
  let arcs = "";
  for (let i = 0; i < 5; i++) {
    const a1 = Math.PI - (i / 5) * Math.PI;
    const a2 = Math.PI - ((i + 1) / 5) * Math.PI;
    const x1 = cx + r * Math.cos(a1), y1 = cy - r * Math.sin(a1);
    const x2 = cx + r * Math.cos(a2), y2 = cy - r * Math.sin(a2);
    arcs += `<path d="M ${x1} ${y1} A ${r} ${r} 0 0 1 ${x2} ${y2}" stroke="${insufficient ? "#616161" : colors[i]}" stroke-width="5" fill="none"/>`;
  }
  const s = insufficient ? 0 : Math.max(-1, Math.min(1, score));
  const angle = Math.PI / 2 - s * (Math.PI / 2);
  const nx = cx + (r - 12) * Math.cos(angle), ny = cy - (r - 12) * Math.sin(angle);
  const needle = insufficient ? "#9e9e9e" : "currentColor"; // 資料不足指針置中灰色
  return `<svg viewBox="0 0 100 56" width="100%">${arcs}
    <line x1="${cx}" y1="${cy}" x2="${nx}" y2="${ny}" stroke="${needle}" stroke-width="2.5"/>
    <circle cx="${cx}" cy="${cy}" r="3.5" fill="${needle}"/></svg>`;
}

function voteText(vote) {
  return { buy: "買入", sell: "賣出", neutral: "中立", insufficient: "資料不足" }[vote] || vote;
}

function renderTA(rating, symbol, interval, opts = {}) {
  if (!rating) return;
  if (!opts.fromLoadTA) state.seq.ta++; // 其他來源渲染使進行中 loadTA 過期
  state.taSymbol = symbol;
  renderTaPeriods();
  const gauges = [["摘要", rating.summary, true], ["震盪指標", rating.oscillators], ["移動平均", rating.moving_averages]];
  $("gauges").innerHTML = gauges.map(([name, g, main]) => `
    <div class="gauge${main ? " main" : ""}">
      <div class="g-label">${name}</div>
      ${gaugeSvg(g?.score)}
      <div class="g-verdict">${esc(g?.label || "資料不足")}</div>
      <div class="g-counts">賣出 ${g?.sell ?? 0}　中立 ${g?.neutral ?? 0}　買入 ${g?.buy ?? 0}</div>
    </div>`).join("");
  const rows = (list) => `<tr><th>名稱</th><th>數值</th><th>判定</th></tr>` + (list || []).map((r) => `<tr>
    <td>${esc(r.name)}</td><td>${Pure.isFiniteNumber(r.value) ? fmt(r.value) : "—"}</td>
    <td class="vote-${esc(r.vote)}">${esc(voteText(r.vote))}</td></tr>`).join("");
  $("osc-table").innerHTML = rows(rating.oscillator_rows);
  $("ma-table").innerHTML = rows(rating.ma_rows);
  const pivots = rating.pivots || [];
  const cell = (v) => (Pure.isFiniteNumber(v) ? fmt(v) : "—"); // 比照 TradingView 空欄
  $("pivot-table").innerHTML = pivots.length
    ? `<tr><th>Pivot</th>${pivots.map((p) => `<th>${esc(p.name)}</th>`).join("")}</tr>`
      + ["r3", "r2", "r1", "p", "s1", "s2", "s3"].map((k) =>
        `<tr><td>${k.toUpperCase()}</td>${pivots.map((p) => `<td>${cell(p[k])}</td>`).join("")}</tr>`).join("")
    : "";
  $("pivot-note").textContent = rating.pivot_note;
  $("ta-note").textContent = `依 TradingView 公開規則自算，資料時間 ${INTRADAY.has(interval) ? fmtTime(rating.data_time) : fmtDateET(rating.data_time)}`;
}
function applyTaExpanded() {
  $("ta-detail").classList.toggle("hidden", !state.taExpanded);
  $("gauges").classList.toggle("expanded", state.taExpanded);
  $("ta-more").textContent = state.taExpanded ? "收合" : "More technicals";
}

/* ---------- 指標對話框 ---------- */
const INDICATOR_DEFS = [
  ["volume", "Volume"],
  ["ma", "Moving Average", [["ma_periods", "週期（逗號分隔）", "list"]]],
  ["ema", "Moving Average Exponential", [["ema_periods", "週期（逗號分隔）", "list"]]],
  ["bollinger", "Bollinger Bands", [["bollinger_period", "週期", "int", 2, 500], ["bollinger_mult", "倍數", "num", 0.1, 10]]],
  ["envelope", "Envelope", [["envelope_period", "週期", "int", 2, 500], ["envelope_pct", "百分比", "num", 0.1, 50]]],
  ["vwap", "VWAP（僅分鐘／小時週期）"],
  ["rsi", "Relative Strength Index（7、14）"],
  ["macd", "MACD"],
  ["stochastic", "Stochastic"],
  ["cci", "Commodity Channel Index"],
  ["adx", "Average Directional Index"],
  ["atr", "Average True Range"],
  ["obv", "On Balance Volume"],
];
function renderIndicatorsPanel() {
  const s = state.settings, panel = $("indicators-panel");
  panel.innerHTML = INDICATOR_DEFS.map(([key, label, params]) => `
    <div class="ind-row"><label><input type="checkbox" data-ind="${key}" ${s[key] ? "checked" : ""}>${esc(label)}</label>
      <span class="ind-params">${(params || []).map(([k, title, type]) => (type === "list"
        ? `<input type="text" data-param="${k}" title="${title}" aria-label="${title}" value="${esc(s[k].join(", "))}">`
        : `<input type="number" data-param="${k}" title="${title}" aria-label="${title}" step="${type === "int" ? 1 : 0.1}" value="${esc(s[k])}">`)).join("")}</span></div>`).join("")
    + (state.layout > 1 ? `<p class="muted">多圖版面的副圖只顯示 RSI，其餘副圖請切回單圖。</p>` : "");
  panel.querySelectorAll("[data-ind]").forEach((cb) => cb.addEventListener("change", () => {
    s[cb.dataset.ind] = cb.checked;
    applySettings();
  }));
  const defs = new Map(INDICATOR_DEFS.flatMap(([, , params]) => params || []).map((p) => [p[0], p]));
  panel.querySelectorAll("[data-param]").forEach((input) => input.addEventListener("change", () => {
    const [key, , type, min, max] = defs.get(input.dataset.param);
    const show = () => { input.value = type === "list" ? s[key].join(", ") : s[key]; };
    let value;
    if (type === "list") {
      value = [...new Set(input.value.split(/[,，\s]+/).filter(Boolean).map(Number))];
      if (!value.length || value.length > 8 || value.some((x) => !Number.isInteger(x) || x < 1 || x > 500)) {
        toast("週期須為 1–500 的整數，最多 8 個", true); show(); return;
      }
    } else {
      value = input.value.trim() === "" ? NaN : Number(input.value);
      if (!(value >= min && value <= max) || (type === "int" && !Number.isInteger(value))) {
        toast(`參數須在 ${min}–${max} 之間`, true); show(); return;
      }
    }
    s[key] = value;
    show();
    applySettings();
  }));
}

async function applySettings() {
  const seq = ++state.seq.settings; // B2
  try {
    await invoke("set_setting", { key: "indicators", value: JSON.stringify(state.settings) });
  } catch (e) {
    toast(`指標設定儲存失敗（本次仍套用）：${e}`, true); // F16
  }
  if (seq !== state.seq.settings) return;
  for (const cell of [...state.cells]) {
    if (!cell.data) continue;
    const dataRef = cell.data;
    try {
      const res = await invoke("analyze", {
        candles: dataRef.candles, settings: state.settings,
        gmtoffset: dataRef.meta.gmtoffset, interval: cell.interval,
        dailyCandles: dataRef.daily_candles ?? null, replay: false,
      });
      if (seq !== state.seq.settings || cell.data !== dataRef) return; // 過期丟棄
      dataRef.bundle = res.bundle;
      dataRef.rating = res.rating;
      if (state.replay.active && cell.index === 0) {
        // B4：回放中改指標同時更新全圖與回放 bundle，退出不截斷
        const replayIndex = state.replay.index;
        const truncated = dataRef.candles.slice(0, replayIndex + 1);
        const rres = await invoke("analyze", {
          candles: truncated, settings: state.settings,
          gmtoffset: dataRef.meta.gmtoffset, interval: cell.interval,
          dailyCandles: dataRef.daily_candles ?? null, replay: true,
        });
        if (seq !== state.seq.settings || cell.data !== dataRef) return;
        if (!state.replay.active || state.replay.index !== replayIndex) return;
        state.replay.bundle = rres.bundle;
        state.replay.bundleIndex = replayIndex;
        state.replay.rating = rres.rating;
        state.replay.ratingIndex = replayIndex;
        cell.render(replayRangeOpts(Pure.replayRangeFor(
          cell.chart.timeScale().getVisibleLogicalRange(), replayIndex, dataRef.candles.length),
          dataRef.candles.length));
        renderTA(rres.rating, cell.symbol, cell.interval);
      } else {
        cell.render({ keepRange: true }); // F11 保留可視範圍
        if (cell.index === state.activeCell && !state.taInterval && !state.replay.active) {
          renderTA(res.rating, cell.symbol, cell.interval);
        }
      }
    } catch (e) {
      if (seq === state.seq.settings) toast(`指標套用失敗（${cell.symbol}）：${e}`, true);
    }
  }
}

/* ---------- 畫線 ---------- */
let drawingDraft = null; // {kind, symbol, points:[{time,price}]}（v0.1.1 綁代號）
/* 清舊畫線狀態與畫布（切代號/交換/buildGrid/載入失敗）：不讓舊代號畫線誤導 */
function clearDrawingsState(opts = {}) {
  state.seq.drawings++; // 進行中的 loadDrawings 過期
  state.drawings = [];
  state.drawingsSymbol = null;
  state.selectedDrawing = null;
  if (!opts.keepDraft) drawingDraft = null;
  const cell = cell0();
  if (cell?.canvas) {
    const ctx = cell.canvas.getContext("2d");
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, cell.canvas.width, cell.canvas.height);
  }
}
function cell0() { return state.cells[0]; }
function parsePoints(d) {
  try {
    const pts = JSON.parse(d.points);
    if (Array.isArray(pts)) return pts;
    throw new Error("points 不是陣列");
  } catch (e) {
    if (!d._invalidWarned) {
      d._invalidWarned = true;
      toast(`畫線資料損壞已略過一條（id=${d.id}）：${e.message || e}`, true);
    }
    return [];
  }
}
/* F7：timeToCoordinate 為 null 時以 logical 座標內插/外插 */
function timeToX(cell, time) {
  const ts = cell.chart.timeScale();
  const x = ts.timeToCoordinate(time);
  if (x !== null) return x;
  const cs = cell.displayCandles();
  if (!cs.length) return null;
  let frac;
  if (cs.length === 1) {
    frac = 0;
  } else if (time <= cs[0].time) {
    const dt = cs[1].time - cs[0].time || 1;
    frac = (time - cs[0].time) / dt;
  } else if (time >= cs[cs.length - 1].time) {
    const dt = cs[cs.length - 1].time - cs[cs.length - 2].time || 1;
    frac = (cs.length - 1) + (time - cs[cs.length - 1].time) / dt;
  } else {
    let lo = 0, hi = cs.length - 1;
    while (hi - lo > 1) {
      const mid = (lo + hi) >> 1;
      if (cs[mid].time <= time) lo = mid; else hi = mid;
    }
    const dt = cs[hi].time - cs[lo].time || 1;
    frac = lo + (time - cs[lo].time) / dt;
  }
  return ts.logicalToCoordinate(frac);
}
function xToTime(cell, x) {
  const ts = cell.chart.timeScale();
  const time = ts.coordinateToTime(x);
  if (time !== null) return time;
  const logical = ts.coordinateToLogical(x); // F7 反推（未來/過去皆可）
  if (logical === null || logical === undefined) return null;
  const cs = cell.displayCandles();
  if (!cs.length) return null;
  if (cs.length === 1) return cs[0].time;
  let t;
  if (logical <= 0) {
    const dt = cs[1].time - cs[0].time;
    t = cs[0].time + logical * dt;
  } else if (logical >= cs.length - 1) {
    const dt = cs[cs.length - 1].time - cs[cs.length - 2].time;
    t = cs[cs.length - 1].time + (logical - (cs.length - 1)) * dt;
  } else {
    const lo = Math.floor(logical);
    t = cs[lo].time + (logical - lo) * (cs[lo + 1].time - cs[lo].time);
  }
  return Math.round(t);
}
function pointToXY(cell, pt) {
  const x = timeToX(cell, pt.time);
  const y = cell.mainSeries ? cell.mainSeries.priceToCoordinate(pt.price) : null;
  return x === null || y === null ? null : { x, y };
}
function xyToPoint(cell, x, y) {
  const time = xToTime(cell, x);
  const price = cell.mainSeries ? cell.mainSeries.coordinateToPrice(y) : null;
  return time === null || price === null ? null : { time, price };
}

async function loadDrawings(symbol) {
  const seq = ++state.seq.drawings; // B2
  try {
    const items = await invoke("drawings_list", { symbol });
    if (seq !== state.seq.drawings || cell0()?.symbol !== symbol) return;
    state.drawings = items;
    state.drawingsSymbol = symbol;
    state.selectedDrawing = null;
    drawDrawings();
  } catch (e) {
    if (seq === state.seq.drawings) {
      clearDrawingsState({ keepDraft: true }); // 失敗不留舊代號畫線
      toast(`畫線載入失敗（${symbol}）：${e}`, true);
    }
  }
}

/* B1：undo/redo 堆疊依 symbol 分開 */
function stacksFor(symbol) {
  if (!state.drawingStacks.has(symbol)) state.drawingStacks.set(symbol, { undo: [], redo: [] });
  return state.drawingStacks.get(symbol);
}
function snapshotDrawings() {
  return state.drawings.map((d) => ({ kind: d.kind, points: d.points, color: d.color }));
}
function pushUndoSnapshot(symbol, snapshotJson) {
  const st = stacksFor(symbol);
  st.undo.push({ symbol, items: snapshotJson });
  if (st.undo.length > 50) st.undo.shift();
  st.redo = [];
}
async function restoreDrawings(entry) {
  const items = JSON.parse(entry.items);
  const result = await invoke("drawings_replace", { symbol: entry.symbol, items });
  if (cell0()?.symbol === entry.symbol) {
    state.drawings = result;
    state.drawingsSymbol = entry.symbol;
    state.selectedDrawing = null;
    drawDrawings();
    return true;
  }
  // 後端已還原原代號，但畫面已切走：重載目前代號畫線，不覆寫（B1）
  toast(`畫線已還原至 ${entry.symbol}（目前顯示 ${cell0()?.symbol}，未覆寫）`);
  await loadDrawings(cell0().symbol);
  return false;
}
function drawingsReady() {
  const cell = cell0();
  return !!cell && state.drawingsSymbol === cell.symbol;
}
async function undoRedo(direction) {
  const cell = cell0();
  if (!cell || state.drawingBusy) return;
  if (!drawingsReady()) { toast("畫線載入中，請稍候再復原/重做", true); return; }
  const symbol = cell.symbol;
  const st = stacksFor(symbol);
  const from = direction === "undo" ? st.undo : st.redo;
  const to = direction === "undo" ? st.redo : st.undo;
  if (!from.length) { toast(`${symbol} 無可${direction === "undo" ? "復原" : "重做"}的畫線`); return; }
  const entry = from.pop();
  if (entry.symbol !== symbol) { // 保險：不覆寫其他代號
    from.push(entry);
    toast(`畫線堆疊屬於 ${entry.symbol}，不套用到 ${symbol}`, true);
    return;
  }
  const current = { symbol, items: JSON.stringify(snapshotDrawings()) };
  to.push(current);
  state.drawingBusy = true;
  try {
    await restoreDrawings(entry);
  } catch (e) {
    // B1/F16：restore 失敗把項目放回堆疊並 toast
    const idx = to.indexOf(current);
    if (idx >= 0) to.splice(idx, 1);
    from.push(entry);
    toast(`畫線${direction === "undo" ? "復原" : "重做"}失敗，已還原堆疊：${e}`, true);
  } finally {
    state.drawingBusy = false;
  }
}

/* 繪圖區（扣掉左右價格軸與時間軸），畫線座標以此為原點 */
function plotArea(cell) {
  const wrap = cell.canvas.parentElement;
  const axis = (side) => { try { return cell.chart.priceScale(side).width() || 0; } catch { return 0; } };
  const left = compareLeftVisible(cell) ? axis("left") : 0;
  return {
    left,
    w: Math.max(0, wrap.clientWidth - left - axis("right")),
    h: Math.max(0, wrap.clientHeight - cell.chart.timeScale().height()),
  };
}
const FIB_LEVELS = [0, 0.236, 0.382, 0.5, 0.618, 0.786, 1];
function drawDrawings() {
  const cell = cell0();
  if (!cell || !cell.canvas || !cell.data) return;
  const wrap = cell.canvas.parentElement;
  const fullW = wrap.clientWidth, fullH = wrap.clientHeight;
  if (!fullW || !fullH) return;
  const { left, w, h } = plotArea(cell);
  const dpr = window.devicePixelRatio || 1; // M2 HiDPI
  const pw = Math.round(fullW * dpr), ph = Math.round(fullH * dpr);
  if (cell.canvas.width !== pw) cell.canvas.width = pw;
  if (cell.canvas.height !== ph) cell.canvas.height = ph;
  cell.canvas.style.width = fullW + "px";
  cell.canvas.style.height = fullH + "px";
  const ctx = cell.canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0); // 座標仍用 CSS 像素
  ctx.clearRect(0, 0, fullW, fullH);
  // 只畫在繪圖區：不蓋住價格軸/時間軸；左軸（比較線）開啟時座標跟著平移
  ctx.save();
  ctx.translate(left, 0);
  ctx.beginPath(); ctx.rect(0, 0, w, h); ctx.clip();
  let all = [...state.drawings];
  if (drawingDraft) {
    all.push({ id: -1, kind: drawingDraft.kind, points: JSON.stringify(drawingDraft.points), color: "#fdd835" });
  }
  if (state.replay.active) {
    // v0.1.4：未來畫線（任一點晚於截斷點）整條隱藏，不洩漏未來
    const cutoff = cell.displayCandles().at(-1)?.time;
    all = all.filter((d) => Pure.drawingVisibleInReplay(parsePoints(d), cutoff));
  }
  for (const d of all) {
    const raw = parsePoints(d);
    const pts = raw.map((p) => pointToXY(cell, p)).filter(Boolean);
    if (!pts.length) continue;
    ctx.strokeStyle = d.id === state.selectedDrawing ? "#fdd835" : (d.color || "#2962ff");
    ctx.fillStyle = ctx.strokeStyle;
    ctx.lineWidth = d.id === state.selectedDrawing ? 2.5 : 1.8;
    ctx.beginPath();
    if (d.kind === "hline") {
      ctx.moveTo(0, pts[0].y); ctx.lineTo(w, pts[0].y);
    } else if (d.kind === "trendline" && pts.length >= 2) {
      ctx.moveTo(pts[0].x, pts[0].y); ctx.lineTo(pts[1].x, pts[1].y);
    } else if (d.kind === "ray" && pts.length >= 2) {
      // M1：依方向延伸到畫布邊（dx 負往左、垂直往 dy）
      const dx = pts[1].x - pts[0].x, dy = pts[1].y - pts[0].y;
      let t = Infinity;
      if (dx > 0) t = Math.min(t, (w - pts[0].x) / dx);
      if (dx < 0) t = Math.min(t, (0 - pts[0].x) / dx);
      if (dy > 0) t = Math.min(t, (h - pts[0].y) / dy);
      if (dy < 0) t = Math.min(t, (0 - pts[0].y) / dy);
      if (!Number.isFinite(t) || t < 0) t = 1;
      ctx.moveTo(pts[0].x, pts[0].y);
      ctx.lineTo(pts[0].x + dx * t, pts[0].y + dy * t);
    } else if (d.kind === "rect" && pts.length >= 2) {
      ctx.rect(pts[0].x, pts[0].y, pts[1].x - pts[0].x, pts[1].y - pts[0].y);
      ctx.save();
      ctx.globalAlpha = 0.12; ctx.fill(); ctx.restore();
      ctx.beginPath();
      ctx.rect(pts[0].x, pts[0].y, pts[1].x - pts[0].x, pts[1].y - pts[0].y);
    } else if (d.kind === "fib" && pts.length >= 2) {
      ctx.font = "11px sans-serif";
      for (const lv of FIB_LEVELS) {
        const y = pts[0].y + (pts[1].y - pts[0].y) * lv;
        const price = raw[0].price + (raw[1].price - raw[0].price) * lv;
        ctx.moveTo(Math.min(pts[0].x, pts[1].x), y);
        ctx.lineTo(w, y);
        ctx.fillText(`${lv}  ${fmt(price)}`, Math.min(pts[0].x, pts[1].x) + 4, y - 3);
      }
    }
    ctx.stroke();
    for (const p of pts) {
      ctx.beginPath(); ctx.arc(p.x, p.y, 3, 0, Math.PI * 2); ctx.fill();
    }
  }
  ctx.restore();
}

function segmentDist(x, y, a, b, clampT) {
  const len2 = (b.x - a.x) ** 2 + (b.y - a.y) ** 2;
  if (len2 === 0) return Math.hypot(x - a.x, y - a.y);
  let t = ((x - a.x) * (b.x - a.x) + (y - a.y) * (b.y - a.y)) / len2;
  t = clampT === "ray" ? Math.max(0, t) : Math.max(0, Math.min(1, t));
  return Math.hypot(x - (a.x + t * (b.x - a.x)), y - (a.y + t * (b.y - a.y)));
}
function distToDrawing(cell, d, x, y) {
  const pts = parsePoints(d).map((p) => pointToXY(cell, p)).filter(Boolean);
  if (!pts.length) return Infinity;
  if (d.kind === "hline") return Math.abs(y - pts[0].y);
  if (pts.length < 2) return Math.hypot(x - pts[0].x, y - pts[0].y);
  const [a, b] = pts;
  if (d.kind === "rect") {
    const inX = x >= Math.min(a.x, b.x) && x <= Math.max(a.x, b.x);
    const inY = y >= Math.min(a.y, b.y) && y <= Math.max(a.y, b.y);
    return inX && inY ? 0 : Infinity;
  }
  if (d.kind === "fib") {
    // M2：含各水平線距離（線段自 minX 延伸至畫布右緣）
    const { w } = plotArea(cell);
    let best = Infinity;
    for (const lv of FIB_LEVELS) {
      const ly = a.y + (b.y - a.y) * lv;
      best = Math.min(best, segmentDist(x, y, { x: Math.min(a.x, b.x), y: ly }, { x: w, y: ly }, "segment"));
    }
    return best;
  }
  return segmentDist(x, y, a, b, d.kind === "ray" ? "ray" : "segment");
}
function pickDrawing(cell, x, y) {
  let best = null, bestDist = 8;
  const cutoff = state.replay.active ? cell.displayCandles().at(-1)?.time : null;
  for (const d of state.drawings) {
    if (cutoff !== null && !Pure.drawingVisibleInReplay(parsePoints(d), cutoff)) continue;
    const dist = distToDrawing(cell, d, x, y);
    if (dist < bestDist) { bestDist = dist; best = d.id; }
  }
  state.selectedDrawing = best;
  drawDrawings();
}

function initDrawingCanvas(cell) {
  const canvas = cell.canvas;
  canvas.style.pointerEvents = "none";
  cell.resizeObserver = new ResizeObserver(() => drawDrawings()); // F1 destroy 時 disconnect
  cell.resizeObserver.observe(canvas.parentElement);

  canvas.addEventListener("mousedown", async (e) => {
    if (e.button !== 0) return; // 只左鍵畫線/選取
    const rect = canvas.getBoundingClientRect();
    const area = plotArea(cell);
    const x = e.clientX - rect.left - area.left, y = e.clientY - rect.top;
    if (x < 0 || x > area.w || y > area.h) return; // 點在價格軸/時間軸上
    if (state.tool === "cursor") { pickDrawing(cell, x, y); return; }
    const pt = xyToPoint(cell, x, y);
    if (!pt || pt.time <= 0 || !Number.isFinite(pt.price)) {
      toast("此位置無法換算時間/價格，未新增畫線", true); return;
    }
    if (state.replay.active && pt.time > (cell.displayCandles().at(-1)?.time ?? 0)) {
      toast("回放中不可在截斷點之後新增畫線（未來區）", true); return;
    }
    if (!drawingsReady()) { toast("畫線載入中，請稍候再畫", true); return; }
    const symbol = cell.symbol;
    const before = JSON.stringify(snapshotDrawings());
    try {
      if (state.tool === "hline") {
        const d = await invoke("drawing_add", {
          symbol, kind: "hline", points: JSON.stringify([pt]), color: "#2962ff",
        });
        pushUndoSnapshot(symbol, before); // 成功才進堆疊（F16）
        if (cell0()?.symbol === symbol) state.drawings.push(d);
        setTool("cursor"); // 比照 TradingView，畫完一條回到游標
        drawDrawings();
        return;
      }
      if (!drawingDraft || drawingDraft.symbol !== symbol) {
        drawingDraft = { kind: state.tool, symbol, points: [pt] };
      } else {
        const kind = drawingDraft.kind;
        const points = [...drawingDraft.points, pt];
        const d = await invoke("drawing_add", {
          symbol, kind, points: JSON.stringify(points), color: "#2962ff",
        });
        pushUndoSnapshot(symbol, before);
        if (cell0()?.symbol === symbol) state.drawings.push(d);
        setTool("cursor");
      }
    } catch (err) {
      drawingDraft = null; // F16：後端失敗清 draft、堆疊未被污染
      toast(`畫線新增失敗：${err}`, true);
    }
    drawDrawings();
  });
  canvas.addEventListener("mousemove", (e) => {
    if (!drawingDraft) return;
    const rect = canvas.getBoundingClientRect();
    const pt = xyToPoint(cell, e.clientX - rect.left - plotArea(cell).left, e.clientY - rect.top);
    if (!pt) return;
    const saved = drawingDraft;
    drawingDraft = { kind: saved.kind, symbol: saved.symbol, points: [saved.points[0], pt] };
    drawDrawings();
    drawingDraft = saved;
  });
}

function setTool(tool) {
  state.tool = tool;
  drawingDraft = null;
  document.querySelectorAll("#draw-tools .tool").forEach((b) =>
    b.classList.toggle("active", b.dataset.tool === tool));
  const cell = cell0();
  if (cell?.canvas) {
    cell.canvas.style.pointerEvents = tool === "cursor" ? "none" : "auto";
    cell.canvas.classList.toggle("drawing", tool !== "cursor");
  }
  if (tool !== "cursor" && state.activeCell !== 0) {
    toast("畫線只能用在左上角的圖");
  }
}

/* ---------- Replay ---------- */
function onChartClick(cell, param) {
  if (cell.index !== 0) return;
  if (state.replay.picking) {
    if (!param.time || !cell.data) return;
    const idx = cell.data.candles.findIndex((c) => c.time >= param.time);
    if (idx < 10) { toast("起點太靠前，請選第 10 根之後"); return; }
    startReplay(idx);
  } else if (state.tool === "cursor" && param.point) {
    pickDrawing(cell, param.point.x, param.point.y);
  }
}

function clearTA(msg) {
  state.seq.ta++;
  $("gauges").innerHTML = "";
  $("osc-table").innerHTML = "";
  $("ma-table").innerHTML = "";
  $("pivot-table").innerHTML = "";
  $("pivot-note").textContent = "";
  $("ta-note").textContent = msg;
}
/* 回放 render 範圍選項：早期 index 保留手動寬度時 from 可遠小於 -30，
   放寬左緣下限與寬度上限對齊 replayRangeFor，右緣守衛仍擋未來空白。 */
function replayRangeOpts(range, total) {
  return {
    range, rangeTotal: total,
    rangeMinFrom: 4 - Math.max(144, total + 8),
    rangeMaxWidth: Math.max(144, total + 8),
  };
}
async function updateReplay() {
  const cell = cell0();
  if (!cell?.data || !state.replay.active) return;
  const seq = ++state.seq.replay; // B2
  const index = state.replay.index;
  // F3：先立即以截斷資料重繪主圖/詳情/Watchlist，舊 TA 清除，不洩漏未來
  // v0.1.4：保留手動縮放寬度，右緣錨定回放點；步進跟隨不重置縮放
  const replayRange = Pure.replayRangeFor(
    cell.chart.timeScale().getVisibleLogicalRange(), index, cell.data.candles.length);
  cell.render(replayRangeOpts(replayRange, cell.data.candles.length));
  renderDetail(state.cells[state.activeCell] || cell);
  renderWatchlist();
  if (state.replay.ratingIndex !== index) clearTA("載入中…");
  const symbol = cell.symbol, interval = cell.interval;
  const candles = cell.data.candles.slice(0, index + 1);
  try {
    const res = await invoke("analyze", {
      candles, settings: state.settings,
      gmtoffset: cell.data.meta.gmtoffset, interval,
      dailyCandles: cell.data.daily_candles ?? null, replay: true,
    });
    if (seq !== state.seq.replay || !state.replay.active || state.replay.index !== index) return;
    if (cell0()?.symbol !== symbol || cell0()?.interval !== interval) return;
    state.replay.bundle = res.bundle; // B4 與全圖 bundle 分離
    state.replay.bundleIndex = index;
    state.replay.rating = res.rating;
    state.replay.ratingIndex = index;
    cell.render(replayRangeOpts(replayRange, cell.data.candles.length));
    renderTA(res.rating, symbol, interval); // F3 TA 強制回放 rating（面板週期亦然）
    renderDetail(state.cells[state.activeCell] || cell); // 詳情截斷凍結/旁格遮罩
    renderWatchlist(); // F3 Watchlist 遮罩
    const last = candles[candles.length - 1];
    const hiddenDrawings = state.drawings.filter(
      (d) => !Pure.drawingVisibleInReplay(parsePoints(d), last?.time)).length;
    $("replay-info").textContent =
      (INTRADAY.has(interval) ? fmtTime(last?.time) : fmtDateET(last?.time))
      + (hiddenDrawings ? `　未來畫線已隱藏 ${hiddenDrawings} 條` : "");
  } catch (e) {
    if (seq === state.seq.replay) {
      toast(`回放載入失敗：${e}`, true);
    }
  }
}

/* 開啟回放：先顯示完整圖讓使用者點選起點，選定後才截斷 */
function enterReplay() {
  const cell = cell0();
  if (!cell?.data) { toast("主圖資料尚未載入，無法回放", true); return; }
  if (state.replay.active) exitReplay();
  setTool("cursor");
  state.replay.picking = true;
  $("replay-info").textContent = "在圖上點選回放起點";
  syncReplayBar();
}
function startReplay(index) {
  const cell = cell0();
  Object.assign(state.replay, {
    active: true, picking: false, index, bundle: null, rating: null, bundleIndex: null, ratingIndex: null,
    savedRange: cell.chart.timeScale().getVisibleLogicalRange(),
  });
  syncReplayBar();
  applyReplayMasks();
  freezeDividend();
  updateReplay();
}
function syncReplayBar() {
  const r = state.replay, open = r.active || r.picking;
  $("replay-bar").classList.toggle("hidden", !open);
  $("btn-replay").classList.toggle("on", open);
  $("replay-pick").classList.toggle("on", r.picking);
  $("replay-play").disabled = $("replay-step").disabled = !r.active;
  $("replay-play").innerHTML = rvIcon(r.playing ? "pause" : "play");
}
function setReplayPlaying(on) {
  clearInterval(state.replay.timer);
  state.replay.playing = on;
  if (on) state.replay.timer = setInterval(() => { if (!stepReplay()) setReplayPlaying(false); }, 600);
  syncReplayBar();
}
function stepReplay() {
  const cell = cell0();
  if (!state.replay.active || !cell?.data || state.replay.index >= cell.data.candles.length - 1) return false;
  state.replay.index += 1;
  updateReplay();
  return true;
}

function exitReplay(opts = {}) {
  const wasActive = state.replay.active;
  if (!wasActive && !state.replay.picking) return;
  clearInterval(state.replay.timer);
  state.replay.active = false;
  state.replay.playing = false;
  state.replay.picking = false;
  state.replay.bundle = null; // B4 退出 render 全圖版，不截斷
  state.replay.rating = null;
  state.replay.bundleIndex = null;
  state.replay.ratingIndex = null;
  state.seq.replay++;
  syncReplayBar();
  if (!wasActive) return; // 還在選起點，圖表沒動過
  applyReplayMasks(); // 解除多圖遮罩
  renderWatchlist(); // 解除遮罩
  if (opts.skipRender) { state.replay.savedRange = null; clearTA("技術分析載入中…"); return; }
  const cell = cell0();
  const active = state.cells[state.activeCell] || cell;
  const savedRange = state.replay.savedRange;
  state.replay.savedRange = null;
  if (cell?.data) {
    // v0.1.4：退出回放還原進入前的手動縮放/位置
    cell.render(savedRange
      ? { range: savedRange, rangeTotal: cell.data.candles.length }
      : { keepRange: true });
  }
  if (active?.data) {
    renderDetail(active);
    if (state.taInterval) loadTA();
    else renderTA(active.data.rating, active.symbol, active.interval);
  }
  if (active) loadDividend(active.symbol, { force: true }); // 解除凍結重載除息
  refreshQuotes({ silent: true }); // 恢復 Watchlist 價格顯示
}

/* ---------- 提醒（F9） ---------- */
async function loadAlerts() {
  const seq = ++state.seq.alerts;
  try {
    const items = await invoke("alerts_list");
    if (seq !== state.seq.alerts) return;
    state.alerts = items;
    renderAlerts();
  } catch (e) {
    toast(`提醒載入失敗：${e}`, true); // F16
  }
}
function renderAlerts() {
  $("alerts-list").innerHTML = state.alerts.length
    ? state.alerts.map((a) => `<div class="alert-row ${a.active ? "" : "triggered"}">
        <span>${esc(a.symbol)} ${a.direction === "above" ? "上穿" : "下穿"} ${fmt(a.price)}
        ${a.active ? "" : `（已觸發 ${esc(fmtTime(a.triggered_at))}）`}</span>
        <button class="wl-del" data-alert-del="${esc(a.id)}" title="刪除提醒">×</button></div>`).join("")
    : `<div class="muted">尚無提醒</div>`;
  $("alerts-list").querySelectorAll("[data-alert-del]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      try {
        await invoke("alert_delete", { id: Number(btn.dataset.alertDel) });
        toast("提醒已刪除");
        loadAlerts();
      } catch (e) { toast(`提醒刪除失敗：${e}`, true); } // F16
    });
  });
}
function checkAlerts(quote) {
  if (state.replay.active) return; // 回放中暫停且不更新基準（refreshQuotes 凍結 prevPrices）
  if (quote.price === null || quote.price === undefined) return;
  const prev = state.prevPrices.get(quote.symbol);
  if (prev === undefined) return; // F9 首次檢查只建基準，不觸發
  for (const a of state.alerts) {
    if (!a.active || a.symbol !== quote.symbol) continue;
    // F9 須真穿越：prev 在另一側
    const hit = a.direction === "above"
      ? prev < a.price && quote.price >= a.price
      : prev > a.price && quote.price <= a.price;
    if (!hit) continue;
    a.active = false;
    renderAlerts();
    invoke("alert_trigger", { id: a.id })
      .then(() => loadAlerts())
      .catch((e) => { // F9 寫回失敗還原本地 active
        a.active = true;
        renderAlerts();
        toast(`到價提醒觸發寫回失敗（${a.symbol}），已還原啟用狀態：${e}`, true);
      });
    toast(`到價提醒：${a.symbol} 現價 ${fmt(quote.price)} 已${a.direction === "above" ? "上穿" : "下穿"} ${fmt(a.price)}`);
  }
}

/* ---------- 版面/狀態持久化 ---------- */
function uiStateData() {
  return JSON.stringify({
    layoutVersion: 4,
    layout: state.layout, chartType: state.chartType, prePost: state.prePost,
    theme: state.theme, compareSymbol: state.compareSymbol,
    // 載入失敗的代號不存檔，下次開啟回到上一個成功的代號
    cells: state.cells.map((c) => (c.data || !c.lastGood
      ? { symbol: c.symbol, interval: c.interval } : c.lastGood)),
    layoutName: state.layoutName, activeListId: state.activeListId,
    rightWidth: state.rightWidth, rightTab: state.rightTab, rightOpen: state.rightOpen, wlRatio: state.wlRatio,
    subpaneHeights: state.subpaneHeights, gridCols: state.gridCols, gridRows: state.gridRows,
    taInterval: state.taInterval, taExpanded: state.taExpanded, showVol: state.showVol,
  });
}
let saveTimer = null;
function saveUiState() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => {
    invoke("set_setting", { key: "ui_state", value: uiStateData() })
      .catch((e) => softError("介面狀態儲存失敗", e));
  }, 400);
}
function applyRight() {
  state.rightWidth = Pure.clampNum(state.rightWidth, 260, 560);
  state.wlRatio = Pure.clampNum(state.wlRatio, 0.15, 0.85);
  const css = document.documentElement.style;
  css.setProperty("--right-w", `${state.rightWidth}px`);
  css.setProperty("--wl-h", `${state.wlRatio * 100}%`);
  $("main").classList.toggle("right-closed", !state.rightOpen);
  for (const tab of ["watchlist", "alerts"]) $(`tab-${tab}`).classList.toggle("hidden", state.rightTab !== tab);
  document.querySelectorAll("#right-bar [data-tab]").forEach((b) =>
    b.classList.toggle("active", state.rightOpen && b.dataset.tab === state.rightTab));
}
/* 工具列文字/圖示跟隨作用中圖格 */
function syncToolbar() {
  const cell = state.cells[state.activeCell];
  if (cell) {
    $("tb-symbol-text").textContent = cell.symbol;
    $("btn-interval").textContent = INTERVAL_SHORT[cell.interval];
  }
  $("btn-chart-type").innerHTML = rvIcon(state.chartType);
  $("btn-layout-count").innerHTML = rvIcon(`layout${state.layout}`);
  $("layout-name").textContent = state.layoutName;
  document.querySelectorAll("#range-btns [data-range]").forEach((b) =>
    b.classList.toggle("active", b.dataset.range === cell?.rangePreset));
}
async function applyUiState(json) {
  let d;
  try {
    d = JSON.parse(json);
  } catch (e) {
    toast(`版面資料解析失敗，已用預設版面：${e}`, true);
    d = {};
  }
  exitReplay({ skipRender: true });
  const pick = (v, list, fallback) => (list.includes(v) ? v : fallback);
  state.layout = pick(d.layout, [1, 2, 4], 1);
  state.chartType = pick(d.chartType, Object.keys(CHART_TYPES), "candles");
  // 0.1.1 以前盤前盤後預設開啟會亂圖，舊檔一律回到關閉
  state.prePost = d.prePost === true && (d.layoutVersion >= 4 || !!d.prepostMigratedV011);
  state.theme = pick(d.theme, ["dark", "light"], "dark");
  state.compareSymbol = d.compareSymbol || null;
  state.layoutName = d.layoutName || "Unnamed";
  // 第一次出現成交量欄時把右欄加寬到放得下，之後照使用者調整的寬度
  state.rightWidth = d.showVol === undefined ? Math.max(360, d.layoutVersion >= 4 ? d.rightWidth || 0 : 0) : d.rightWidth;
  state.rightTab = pick(d.rightTab, ["watchlist", "alerts"], "watchlist");
  state.rightOpen = d.rightOpen !== false;
  state.wlRatio = d.wlRatio ?? 0.5;
  state.taExpanded = !!d.taExpanded;
  state.showVol = d.showVol !== false;
  state.subpaneHeights = d.subpaneHeights && typeof d.subpaneHeights === "object" ? d.subpaneHeights : {};
  state.gridCols = Pure.sanitizeGridPair(d.gridCols);
  state.gridRows = Pure.sanitizeGridPair(d.gridRows);
  state.taInterval = TA_PERIODS.includes(d.taInterval) ? d.taInterval : null;
  if (state.watchlists.some((l) => l.id === d.activeListId)) {
    state.activeListId = d.activeListId;
    syncActiveWatchlist();
  }
  state.activeCell = 0;
  applyTheme();
  applyRight();
  applyTaExpanded();
  buildGrid(Array.isArray(d.cells) ? d.cells : []);
  renderWatchlist();
  ensureLogos([...state.watchlist, ...state.cells.map((c) => c.symbol)]);
  refreshQuotes({ silent: true });
  saveUiState();
}
async function saveLayout(name) {
  try {
    const prev = state.layoutName;
    state.layoutName = name;
    try {
      await invoke("layout_save", { name, data: uiStateData() });
    } catch (e) { state.layoutName = prev; throw e; }
    syncToolbar();
    saveUiState();
    toast(`版面已儲存：${name}`);
  } catch (e) { toast(`版面儲存失敗：${e}`, true); }
}
async function saveLayoutAs() {
  const name = await ask({ title: "版面名稱", value: state.layoutName === "Unnamed" ? "" : state.layoutName, ok: "儲存" });
  if (name) await saveLayout(name);
}
async function openLayoutMenu() {
  let names = [];
  try { names = await invoke("layout_list"); } catch (e) { toast(`版面清單載入失敗：${e}`, true); }
  openMenu($("btn-layout-menu"), [
    { label: "另存版面…", onClick: saveLayoutAs },
    ...(names.length ? ["-", { head: "載入版面" }] : []),
    ...names.map((name) => ({
      label: name, active: name === state.layoutName,
      onClick: async () => {
        const seq = ++state.seq.layouts;
        try {
          const data = await invoke("layout_load", { name });
          if (seq !== state.seq.layouts) return;
          if (!data) { toast(`找不到版面：${name}`, true); return; }
          await applyUiState(data);
          state.layoutName = name;
          syncToolbar();
        } catch (e) { toast(`版面載入失敗：${e}`, true); }
      },
      onRemove: async () => {
        if (!await ask({ title: `刪除版面「${name}」？`, ok: "刪除" })) return;
        try {
          await invoke("layout_delete", { name });
          if (state.layoutName === name) { state.layoutName = "Unnamed"; syncToolbar(); saveUiState(); }
        } catch (e) { toast(`版面刪除失敗：${e}`, true); }
      },
    })),
  ]);
}

/* ---------- 截圖（F12） ---------- */
async function takeScreenshot() {
  const cell = state.cells[state.activeCell];
  if (!cell?.chart || !cell.data) { toast("圖表尚未載入，無法截圖", true); return; }
  try {
    const mainShot = cell.chart.takeScreenshot();
    const subShots = cell.subCharts.map((s) => s.chart.takeScreenshot());
    const scale = cell.chartEl.clientWidth ? mainShot.width / cell.chartEl.clientWidth : 1;
    const titleH = Math.round(44 * scale);
    const width = Math.max(mainShot.width, ...subShots.map((s) => s.width));
    const height = titleH + mainShot.height + subShots.reduce((sum, s) => sum + s.height, 0);
    const out = document.createElement("canvas");
    out.width = width; out.height = height;
    const ctx = out.getContext("2d");
    const dark = state.theme === "dark";
    ctx.fillStyle = dark ? "#131722" : "#f0f3fa";
    ctx.fillRect(0, 0, width, height);
    ctx.fillStyle = dark ? "#d1d4dc" : "#131722";
    ctx.font = `bold ${Math.round(16 * scale)}px sans-serif`;
    const m = cell.data.meta;
    const replayTag = state.replay.active && cell.index === 0 ? "（回放中）" : "";
    ctx.fillText(
      `${m.name || cell.symbol} ${cell.symbol} · ${INTERVAL_LABEL[cell.interval]} · ${fmtTime(Math.floor(Date.now() / 1000))}${replayTag}`,
      Math.round(10 * scale), Math.round(28 * scale));
    ctx.drawImage(mainShot, 0, titleH);
    if (cell.index === 0 && cell.canvas) {
      ctx.drawImage(cell.canvas, 0, titleH, mainShot.width, mainShot.height); // 含畫線
    }
    let y = titleH + mainShot.height;
    for (const s of subShots) { ctx.drawImage(s, 0, y); y += s.height; }
    const stamp = fmtTime(Math.floor(Date.now() / 1000)).replace(/[^0-9]/g, "").slice(0, 12);
    const filename = Pure.ensurePngFilename(
      `${cell.symbol.replace(/[^A-Za-z0-9.\-]/g, "_")}-${cell.interval}-${stamp}.png`);
    const path = await invoke("save_screenshot", { filename, dataUrl: out.toDataURL("image/png") });
    toast(`截圖已存檔：${path}`);
  } catch (e) {
    toast(`截圖失敗：${e}`, true); // F12 不假裝成功
  }
}

/* ---------- 工具列 ---------- */
function applyTheme() {
  document.body.classList.toggle("light", state.theme === "light");
}
function toggleTheme() {
  state.theme = state.theme === "dark" ? "light" : "dark";
  applyTheme();
  state.cells.forEach((cell) => {
    const visible = compareLeftVisible(cell);
    const o = chartOptions(cell.interval, cell.axisWidth);
    const opts = { ...o, leftPriceScale: { ...o.leftPriceScale, visible } };
    cell.chart.applyOptions(opts);
    cell.subCharts.forEach((s) => s.chart.applyOptions({
      ...opts, layout: { ...o.layout, attributionLogo: false }, timeScale: { ...o.timeScale, visible: false },
    }));
    requestAnimationFrame(() => cell.alignAxisWidths());
  });
  drawDrawings();
  saveUiState();
}
async function deleteSelectedDrawing() {
  if (!drawingsReady() || state.selectedDrawing === null) return;
  const symbol = cell0().symbol, id = state.selectedDrawing;
  const before = JSON.stringify(snapshotDrawings());
  try {
    await invoke("drawing_delete", { id });
    pushUndoSnapshot(symbol, before);
    if (cell0()?.symbol === symbol) {
      state.drawings = state.drawings.filter((d) => d.id !== id);
      state.selectedDrawing = null;
    }
    drawDrawings();
  } catch (e) { toast(`畫線刪除失敗：${e}`, true); }
}
async function clearDrawings() {
  if (!drawingsReady() || !state.drawings.length) return;
  const symbol = cell0().symbol;
  const before = JSON.stringify(snapshotDrawings());
  try {
    await invoke("drawings_clear", { symbol });
    pushUndoSnapshot(symbol, before);
    if (cell0()?.symbol === symbol) { state.drawings = []; state.selectedDrawing = null; }
    drawDrawings();
  } catch (e) { toast(`畫線清除失敗：${e}`, true); }
}
function openAlertDialog() {
  const cell = state.cells[state.activeCell];
  openModal("alert-dialog");
  $("alert-symbol").value = cell.symbol;
  const price = cell.data?.meta.price;
  $("alert-price").value = price ? price.toFixed(2) : "";
  $("alert-price").select();
}
async function openFinnhubDialog() {
  openModal("finnhub-dialog");
  $("finnhub-key").value = "";
  $("finnhub-status").textContent = "";
  try {
    const on = await invoke("finnhub_key_status");
    $("finnhub-status").textContent = on
      ? `金鑰已設定。目前清單報價來源：${quoteSource().text || "載入中"}${state.quoteNotice ? `。${state.quoteNotice}` : ""}`
      : "尚未設定金鑰，現價使用 Yahoo（可能延遲）";
    $("finnhub-remove").classList.toggle("hidden", !on);
  } catch (e) { $("finnhub-status").textContent = `狀態讀取失敗：${e}`; }
  $("finnhub-key").focus();
}
async function saveFinnhubKey(key) {
  const buttons = [$("finnhub-save"), $("finnhub-remove")];
  buttons.forEach((b) => { b.disabled = true; });
  $("finnhub-status").textContent = key ? "驗證中…" : "移除中…";
  try {
    const on = await invoke("finnhub_key_set", { key });
    closeModals();
    toast(on ? "Finnhub 金鑰已儲存，現價改用即時報價" : "已移除 Finnhub 金鑰，現價改用 Yahoo");
    refreshQuotes();
  } catch (e) {
    $("finnhub-status").textContent = `未儲存：${e}`;
  } finally {
    $("finnhub-key").value = ""; // 不在畫面上留金鑰
    buttons.forEach((b) => { b.disabled = false; });
  }
}
function initToolbar() {
  const submitKey = () => { const k = $("finnhub-key").value.trim(); if (k) saveFinnhubKey(k); else $("finnhub-status").textContent = "請先貼上金鑰"; };
  $("wl-source").addEventListener("click", openFinnhubDialog);
  $("finnhub-save").addEventListener("click", submitKey);
  $("finnhub-key").addEventListener("keydown", (e) => { if (e.key === "Enter") submitKey(); });
  $("finnhub-remove").addEventListener("click", () => saveFinnhubKey(""));
  $("btn-menu").addEventListener("click", () => openMenu($("btn-menu"), [
    { label: "深色主題", active: state.theme === "dark", icon: state.theme === "dark" ? "check" : null, onClick: toggleTheme },
    {
      label: "盤前盤後時段", active: state.prePost, icon: state.prePost ? "check" : null,
      onClick: () => {
        exitReplay({ skipRender: true });
        state.prePost = !state.prePost;
        state.cells.forEach((c) => loadCell(c));
        if (state.taInterval) loadTA();
        saveUiState();
      },
    },
    { label: "Finnhub 即時報價…", onClick: openFinnhubDialog },
    {
      label: "全螢幕", active: !!document.fullscreenElement, icon: document.fullscreenElement ? "check" : null,
      onClick: async () => {
        try {
          if (document.fullscreenElement) await document.exitFullscreen();
          else await document.documentElement.requestFullscreen();
        } catch (e) { toast(`全螢幕切換失敗：${e}`, true); }
      },
    },
  ]));
  $("btn-symbol").addEventListener("click", () => openSearch("搜尋代號", changeSymbol));
  $("btn-compare").addEventListener("click", () => openSearch("比較代號", async (sym) => {
    state.compareSymbol = sym;
    await loadCompare(cell0());
    cell0().render({ keepRange: true });
    saveUiState();
  }));
  $("btn-interval").addEventListener("click", () => openMenu($("btn-interval"),
    Object.entries(INTERVAL_LABEL).map(([iv, label]) => ({
      label, active: state.cells[state.activeCell].interval === iv, onClick: () => changeInterval(iv),
    }))));
  $("btn-chart-type").addEventListener("click", () => openMenu($("btn-chart-type"),
    Object.entries(CHART_TYPES).map(([type, label]) => ({
      label, icon: type, active: state.chartType === type,
      onClick: () => {
        state.chartType = type;
        syncToolbar();
        state.cells.forEach((c) => c.render({ keepRange: true }));
        saveUiState();
      },
    }))));
  $("btn-indicators").addEventListener("click", () => { openModal("indicators-dialog"); renderIndicatorsPanel(); });
  $("btn-alert").addEventListener("click", openAlertDialog);
  $("alerts-add").addEventListener("click", openAlertDialog);
  $("alert-save").addEventListener("click", async () => {
    const symbol = validateSymbol($("alert-symbol").value);
    if (!symbol) return;
    const price = parseFloat($("alert-price").value);
    if (!Number.isFinite(price) || price <= 0) { toast("提醒價格須為正數", true); return; }
    try {
      await invoke("alert_add", { symbol, direction: $("alert-direction").value, price });
      closeModals();
      toast(`已建立提醒：${symbol} ${$("alert-direction").value === "above" ? "上穿" : "下穿"} ${fmt(price)}`);
      await loadAlerts();
      refreshQuotes({ silent: true }); // 立即建基準（首次不觸發）
    } catch (e) { toast(`提醒儲存失敗：${e}`, true); }
  });
  $("btn-replay").addEventListener("click", () => {
    if (state.replay.active || state.replay.picking) exitReplay();
    else enterReplay();
  });
  $("replay-pick").addEventListener("click", enterReplay);
  $("replay-step").addEventListener("click", stepReplay);
  $("replay-play").addEventListener("click", () => setReplayPlaying(!state.replay.playing));
  $("replay-exit").addEventListener("click", () => exitReplay());
  $("btn-undo").addEventListener("click", () => undoRedo("undo"));
  $("btn-redo").addEventListener("click", () => undoRedo("redo"));

  const layoutLabels = { 1: "1 張圖", 2: "2 張圖", 4: "4 張圖" };
  $("btn-layout-count").addEventListener("click", () => openMenu($("btn-layout-count"),
    [1, 2, 4].map((n) => ({
      label: layoutLabels[n], icon: `layout${n}`, active: state.layout === n,
      onClick: () => {
        exitReplay({ skipRender: true });
        state.layout = n;
        buildGrid();
        saveUiState();
      },
    }))));
  $("btn-layout-save").addEventListener("click", () => {
    if (state.layoutName === "Unnamed") saveLayoutAs(); else saveLayout(state.layoutName);
  });
  $("btn-layout-menu").addEventListener("click", openLayoutMenu);
  $("btn-screenshot").addEventListener("click", takeScreenshot);

  document.querySelectorAll("#draw-tools [data-tool]").forEach((btn) =>
    btn.addEventListener("click", () => setTool(btn.dataset.tool)));
  $("tool-trash").addEventListener("click", () => openMenu($("tool-trash"), [
    ...(state.selectedDrawing !== null ? [{ label: "移除選取的畫線", onClick: deleteSelectedDrawing }] : []),
    { label: `移除全部畫線（${state.drawings.length}）`, onClick: clearDrawings },
  ]));
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      closeMenu();
      closeModals();
      if (drawingDraft || state.tool !== "cursor") { setTool("cursor"); drawDrawings(); }
      return;
    }
    if (/INPUT|SELECT|TEXTAREA/.test(document.activeElement?.tagName)) return;
    if (document.querySelector(".modal:not(.hidden)")) return;
    const key = e.key.toLowerCase();
    if (e.key === "Delete" || e.key === "Backspace") deleteSelectedDrawing();
    else if (e.ctrlKey && (key === "y" || (key === "z" && e.shiftKey))) { e.preventDefault(); undoRedo("redo"); }
    else if (e.ctrlKey && key === "z") { e.preventDefault(); undoRedo("undo"); }
  });

  $("range-btns").innerHTML = Pure.RANGE_PRESETS.map((r) =>
    `<button data-range="${r.id}" title="週期 ${INTERVAL_LABEL[r.interval]}">${r.id}</button>`).join("");
  $("range-btns").addEventListener("click", (e) => {
    const id = e.target.dataset.range;
    if (id) state.cells[state.activeCell].applyRangePreset(id);
  });

  $("right-bar").addEventListener("click", (e) => {
    const tab = e.target.closest("[data-tab]")?.dataset.tab;
    if (!tab) return;
    state.rightOpen = !(state.rightOpen && state.rightTab === tab); // 再點一次收起
    state.rightTab = tab;
    applyRight();
    saveUiState();
  });
  $("ta-more").addEventListener("click", () => {
    state.taExpanded = !state.taExpanded;
    applyTaExpanded();
    saveUiState();
  });
  $("right-resizer").addEventListener("pointerdown", (e) => {
    e.preventDefault();
    const start = state.rightWidth;
    dragGesture(e, {
      threshold: 0,
      onMove: (_ev, dx) => { state.rightWidth = start - dx; applyRight(); },
      onEnd: saveUiState,
    });
  });
  $("wl-splitter").addEventListener("pointerdown", (e) => {
    e.preventDefault();
    const box = $("tab-watchlist").getBoundingClientRect();
    dragGesture(e, {
      threshold: 0,
      onMove: (ev) => { state.wlRatio = (ev.clientY - box.top) / box.height; applyRight(); },
      onEnd: saveUiState,
    });
  });
  // 副圖高度拖曳（把手在副圖上緣：往上拉變高），雙擊恢復
  $("grid").addEventListener("pointerdown", (e) => {
    if (!e.target.classList.contains("subpane-resize")) return;
    e.preventDefault();
    const name = e.target.closest(".subpane").dataset.pane;
    const start = subpaneHeightFor(name);
    dragGesture(e, {
      threshold: 0,
      onMove: (_ev, _dx, dy) => {
        state.subpaneHeights[name] = Pure.clampNum(start - dy, 50, 260);
        state.cells.forEach((c) => c.capSubpaneHeights());
      },
      onEnd: saveUiState,
    });
  });
  $("grid").addEventListener("dblclick", (e) => {
    if (!e.target.classList.contains("subpane-resize")) return;
    delete state.subpaneHeights[e.target.closest(".subpane").dataset.pane];
    state.cells.forEach((c) => c.capSubpaneHeights());
    saveUiState();
  });
}

/* ---------- 初始化 ---------- */
function defaultSettings() {
  return {
    defaults_version: 18, ma: false, ma_periods: [5, 10, 20, 60],
    ema: false, ema_periods: [12, 26],
    bollinger: false, bollinger_period: 20, bollinger_mult: 2.0,
    envelope: true, envelope_period: 100, envelope_pct: 2.5,
    vwap: false, rsi: true, macd: false, stochastic: false, cci: false,
    adx: false, atr: false, obv: false, volume: true,
  };
}
function sanitizeSettings(saved) {
  const defaults = defaultSettings();
  const out = Pure.migrateIndicatorSettings(saved, defaults);
  for (const key of ["ma_periods", "ema_periods"]) {
    const arr = Array.isArray(out[key]) ? out[key] : [];
    out[key] = [...new Set(arr.filter((x) => Number.isInteger(x) && x >= 1 && x <= 500))].slice(0, 8);
    if (!out[key].length) out[key] = defaults[key];
  }
  return out;
}
async function init() {
  state.settings = defaultSettings();
  try {
    const saved = await invoke("get_setting", { key: "indicators" });
    if (saved) state.settings = sanitizeSettings(JSON.parse(saved));
  } catch (e) { toast(`指標設定讀取失敗，已用預設：${e}`, true); }
  try {
    await loadWatchlists();
    const recovered = await invoke("watchlist_recovery_notice");
    if (recovered?.length) toast(`已從舊版 Watchlist 救回 ${recovered.length} 檔：${recovered.join("、")}`);
  } catch (e) { toast(`Watchlist 載入失敗：${e}`, true); }
  initDialogs();
  initToolbar();
  initWatchlistUi();
  initGridSplitters();
  initSearch();
  let savedUi = null;
  try {
    savedUi = await invoke("get_setting", { key: "ui_state" });
  } catch (e) { toast(`介面狀態讀取失敗，已用預設版面：${e}`, true); }
  await loadAlerts(); // 先載提醒，報價才含提醒代號建基準
  await applyUiState(savedUi || "{}");
  setInterval(() => { // 30 秒報價＋圖格＋技術分析
    refreshQuotes({ silent: true });
    if (state.replay.active || state.replay.picking || document.hidden) return;
    const drawing = state.tool !== "cursor" || !!drawingDraft;
    state.refreshTick++;
    for (const cell of state.cells) {
      if (drawing && cell.index === 0) continue; // 畫線中不打擾
      if (cell.index !== state.activeCell && state.refreshTick % 2 === 1) continue; // 非作用中格隔次刷新
      loadCell(cell, { keepRange: true, silent: true });
    }
    if (state.taInterval) loadTA({ silent: true });
  }, 30_000);
  updateClock();
  setInterval(updateClock, 1000);
}

init().catch((e) => toast(`初始化失敗：${e}`, true));
