"use strict";
/* RustView 前端純函式（無 DOM / Tauri 依賴）。
   載入順序：index.html 先載 vendor、再載 pure.js、最後 app.js（Tauri 離線相對路徑）。
   瀏覽器掛 window.RustViewPure；Node 測試以 require("./pure.js") 載入。 */
(function (root, factory) {
  const api = factory();
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  if (root) root.RustViewPure = api;
})(typeof window !== "undefined" ? window : null, function () {
  function isFiniteNumber(v) {
    return v !== null && v !== undefined && v !== "" && Number.isFinite(Number(v));
  }
  function clampNum(v, lo, hi) {
    const n = Number(v);
    if (!Number.isFinite(n)) return lo;
    return Math.max(lo, Math.min(hi, n));
  }

  /* 帶狀填色切段：x/upper/lower 任一為 null/undefined/NaN/Infinity，
     或 upper < lower（資料異常）即斷段；每段至少 2 點才回傳。
     v0.1.4 補 x 有限性守衛，NaN x 不進 canvas path。 */
  function bandFillSegments(points) {
    const segments = [];
    let cur = [];
    for (const p of points || []) {
      if (p && isFiniteNumber(p.x) && isFiniteNumber(p.upper) && isFiniteNumber(p.lower)
          && Number(p.upper) >= Number(p.lower)) {
        cur.push(p);
      } else {
        if (cur.length >= 2) segments.push(cur);
        cur = [];
      }
    }
    if (cur.length >= 2) segments.push(cur);
    return segments;
  }

  /* 區間條資訊：
     - 任一值缺失/NaN/Infinity、或 high < low → { valid:false, pct:null, outside:null }
     - high === low 且 price === high → pct 50；price 在其上/下 → 夾 100/0 並標 outside
     - price 超出 [low, high] → pct 夾 0..100，outside = "above" | "below"，rawPct 為未夾值 */
  function rangeInfo(price, low, high) {
    if (![price, low, high].every(isFiniteNumber)) {
      return { valid: false, pct: null, rawPct: null, outside: null };
    }
    const p = Number(price), lo = Number(low), hi = Number(high);
    if (hi < lo) return { valid: false, pct: null, rawPct: null, outside: null };
    const outside = p > hi ? "above" : p < lo ? "below" : null;
    if (hi === lo) {
      const pct = outside === "above" ? 100 : outside === "below" ? 0 : 50;
      return { valid: true, pct, rawPct: pct, outside };
    }
    const rawPct = ((p - lo) / (hi - lo)) * 100;
    return { valid: true, pct: clampNum(rawPct, 0, 100), rawPct, outside };
  }
  /* 相容舊介面：有效回夾後百分比（0..100），無效回 null。 */
  function rangePosition(price, low, high) {
    return rangeInfo(price, low, high).pct;
  }

  /* 多圖比例還原夾值：回 [f, 1-f]，f 夾 0.2..0.8；無效輸入回 [1, 1]。 */
  function sanitizeGridPair(pair) {
    if (!Array.isArray(pair) || pair.length !== 2
        || !pair.every((x) => isFiniteNumber(x) && Number(x) > 0)) {
      return [1, 1];
    }
    const f = Math.round(clampNum(
      Number(pair[0]) / (Number(pair[0]) + Number(pair[1])), 0.2, 0.8) * 10000) / 10000;
    return [f, Math.round((1 - f) * 10000) / 10000];
  }

  /* fixed 下拉定位：依錨點 rect 放在下方，空間不足且上方較大時向上開；
     left/width 夾在視窗內，maxHeight 不超過可用空間。 */
  function dropdownPosition({ anchor, viewportW, viewportH, width, height, gap = 4, margin = 8 }) {
    const vw = Math.max(0, Number(viewportW) || 0);
    const vh = Math.max(0, Number(viewportH) || 0);
    const w = clampNum(width, Math.min(160, Math.max(0, vw - margin * 2)), Math.max(0, vw - margin * 2));
    const left = clampNum(anchor.left, margin, Math.max(margin, vw - margin - w));
    const spaceBelow = Math.max(0, vh - margin - (anchor.bottom + gap));
    const spaceAbove = Math.max(0, anchor.top - gap - margin);
    const wantH = isFiniteNumber(height) ? Number(height) : 300;
    const openUp = wantH > spaceBelow && spaceAbove > spaceBelow;
    const maxHeight = Math.max(60, openUp ? spaceAbove : spaceBelow);
    const shownH = Math.min(wantH, maxHeight);
    const top = openUp
      ? Math.max(margin, anchor.top - gap - shownH)
      : anchor.bottom + gap;
    return { left, top, width: w, maxHeight, openUp };
  }

  /* 截圖檔名強制 .png：去掉路徑分隔、換掉既有副檔名、空名給預設。 */
  function ensurePngFilename(name) {
    let base = String(name ?? "").split(/[\\/]/).pop().trim();
    base = base.replace(/\.[A-Za-z0-9]+$/, "").replace(/^\.+/, "").trim();
    if (!base) base = "rustview-screenshot";
    return `${base}.png`;
  }

  /* 副圖總高上限：可用高 = 格高 - 標題列 - 主圖最小高；
     總高超過時等比縮小（每窗格至少 minEach），回傳各窗格顯示高度。 */
  function capSubpaneHeights(desired, cellHeight, headHeight, mainMinHeight, minEach = 40) {
    const list = (desired || []).map((h) => clampNum(h, minEach, 260));
    const available = Math.max(0, (Number(cellHeight) || 0)
      - (Number(headHeight) || 0) - (Number(mainMinHeight) || 0));
    const total = list.reduce((s, h) => s + h, 0);
    if (!list.length || total <= available) return list;
    if (available <= 0) return list.map(() => minEach);
    const scale = available / total;
    return list.map((h) => Math.max(minEach, Math.floor(h * scale)));
  }

  /* 主圖可見範圍 fit（v0.1.2）：最近 bars 根 + 右側 rightPad 根邊距。
     logical index 0..total-1；to = total-1+rightPad，from = to-(bars+rightPad-1)。 */
  function visibleRangeFor(total, bars = 140, rightPad = 4) {
    const t = Math.max(0, Math.floor(Number(total) || 0));
    if (t === 0) return null;
    const to = t - 1 + rightPad;
    const from = to - (bars + rightPad - 1);
    return { from: t <= bars ? -2 : from, to };
  }

  /* keepRange 合理性（v0.1.2）：舊週期/舊代號殘留範圍會讓資料只佔左側、
     右側大片未來空白。寬度 > 資料+60、右緣超出資料+30、左緣 < -30、
     或寬度 < 5 根（誤縮到極小）皆不合理，呼叫端自動 refit。
     合理範圍內使用者手動縮放完全保留。
     回放早期（index 前段）右緣錨定回放點+4、保留手動寬度時 from 可遠小於
     -30（左側空白是回放點之前的邏輯空間），呼叫端以 opts.minFrom 放寬
     左緣下限、opts.maxWidth 對齊 replayRangeFor 的寬度上限（資料少於
     140 根時 fit 寬 144 仍合理）；右緣守衛不放寬，殘留未來空白仍擋。 */
  function isRangeSane(range, total, opts = {}) {
    if (!range || !isFiniteNumber(range.from) || !isFiniteNumber(range.to)) return false;
    const t = Number(total) || 0;
    if (t <= 0) return false;
    const minFrom = isFiniteNumber(opts?.minFrom) ? Number(opts.minFrom) : -30;
    const maxWidth = isFiniteNumber(opts?.maxWidth) ? Number(opts.maxWidth) : t + 60;
    const width = range.to - range.from;
    return width >= 5 && width <= maxWidth && range.to <= t + 30 && range.from >= minFrom;
  }

  /* 價格軸寬（F2/v0.1.4）：先以標籤估寬作下限，渲染後再以函式庫
     priceScale().width() 實際量測值取最大統一（axisWidthFromMeasured）。
     估寬字寬約 7.5px + padding 14，夾 72..180（大價格/長標籤不裁）。 */
  function axisWidthForLabels(labels) {
    let maxChars = 0;
    for (const l of labels || []) {
      maxChars = Math.max(maxChars, String(l ?? "").length);
    }
    return Math.round(clampNum(maxChars * 7.5 + 14, 72, 180));
  }
  /* 實際量測軸寬統一：取主副圖量測最大值（向上取整），不小於估寬下限，
     夾 72..220；無有效量測回下限。主副圖同寬 K 線與量柱才橫向對齊。 */
  function axisWidthFromMeasured(measuredWidths, floorWidth) {
    const floor = clampNum(floorWidth, 72, 220);
    let max = floor;
    for (const w of measuredWidths || []) {
      if (isFiniteNumber(w)) max = Math.max(max, Math.ceil(Number(w)));
    }
    return Math.round(clampNum(max, 72, 220));
  }

  /* logo 抓取退避（v0.1.4）：第 1 次失敗 5 秒後重試，之後 15/30/60/120，
     上限 300 秒。首字母只是暫態，抓到真 logo 立即換圖。 */
  function logoRetryDelayMs(attempt) {
    const delays = [5000, 15000, 30000, 60000, 120000, 300000];
    const i = Math.max(0, Math.min(delays.length - 1, Math.floor(Number(attempt) || 0)));
    return delays[i];
  }

  /* 面板拖曳邊緣自動捲動（v0.1.4）：指標進入容器上下 edge px 內回捲動量，
     越靠邊越快（上限 maxStep），中間回 0。 */
  function edgeScrollDelta(clientY, rectTop, rectBottom, edge = 48, maxStep = 18) {
    const y = Number(clientY), top = Number(rectTop), bottom = Number(rectBottom);
    if (![y, top, bottom].every(Number.isFinite) || bottom <= top) return 0;
    if (y < top + edge) {
      const ratio = clampNum((top + edge - y) / edge, 0, 1);
      return -Math.max(1, Math.round(maxStep * ratio));
    }
    if (y > bottom - edge) {
      const ratio = clampNum((y - (bottom - edge)) / edge, 0, 1);
      return Math.max(1, Math.round(maxStep * ratio));
    }
    return 0;
  }

  /* 回放可見範圍（v0.1.4）：保留使用者手動縮放寬度，右緣錨定回放點+4 根；
     無舊範圍時 fit 最近 140 根。步進時呼叫端以新 index 重算即跟隨。 */
  function replayRangeFor(prevRange, index, total) {
    const idx = Math.max(0, Math.floor(Number(index) || 0));
    const t = Math.max(0, Math.floor(Number(total) || 0));
    let width = 144;
    if (prevRange && isFiniteNumber(prevRange.from) && isFiniteNumber(prevRange.to)
        && prevRange.to - prevRange.from >= 5) {
      width = Math.min(prevRange.to - prevRange.from, Math.max(144, t + 8));
    }
    const to = idx + 4;
    return { from: to - width, to };
  }

  /* 回放中畫線可見性（v0.1.4）：任一點時間晚於回放截斷點即整條隱藏，
     不洩漏未來畫線；無點/時間異常隱藏。 */
  function drawingVisibleInReplay(points, cutoffTime) {
    if (!Array.isArray(points) || !points.length || !isFiniteNumber(cutoffTime)) return false;
    return points.every((p) => p && isFiniteNumber(p.time) && Number(p.time) <= Number(cutoffTime));
  }

  /* 比較線左軸可見性（v0.1.4 主題切換不重置）：僅主圖格且比較資料存在。 */
  function leftScaleVisible(compareSymbol, cellIndex, hasCompareCandles) {
    return !!(compareSymbol && cellIndex === 0 && hasCompareCandles);
  }

  /* v0.1.6 Watchlist 書籤循環：無→紅→藍→綠→黃→紫→無（TradingView 色票名） */
  const BOOKMARK_CYCLE = [null, "red", "blue", "green", "yellow", "purple"];
  function nextBookmark(current) {
    let i = BOOKMARK_CYCLE.indexOf(current ?? null);
    if (i < 0) i = 0; // 未知值視同無書籤
    return BOOKMARK_CYCLE[(i + 1) % BOOKMARK_CYCLE.length] ?? null;
  }

  /* v0.1.6 拖曳重排：把 visible[from] 移到 visible[to] 位置（to 為放開時
     目標列索引，before=true 插到目標前、false 插到目標後），回新 visible 順序 */
  function moveVisible(visible, from, to, before) {
    const list = [...(visible || [])];
    if (from < 0 || from >= list.length || to < 0 || to >= list.length) return list;
    const [item] = list.splice(from, 1);
    let insertAt = to + (before ? 0 : 1);
    if (from < insertAt) insertAt -= 1;
    list.splice(Math.max(0, Math.min(list.length, insertAt)), 0, item);
    return list;
  }
  /* 篩選中重排映射回完整順序：可見代號依新可見順序填回原本可見位置，
     隱藏代號位置不動；完整順序仍是原集合排列。 */
  function reorderVisible(full, newVisible) {
    const visibleSet = new Set(newVisible || []);
    let i = 0;
    return (full || []).map((sym) => (visibleSet.has(sym) ? newVisible[i++] : sym));
  }

  /* v0.1.6 Watchlist Vol 格式比照截圖：9.38M / 64.62K / 6.8B；
     B 一位小數、M/K 兩位小數，千以下整數。進位跨單位須升單位
     （999999 -> 1.00M，不顯示 1000.00K）。 */
  function compactVolume(n) {
    if (!isFiniteNumber(n)) return "未填寫";
    let v = Number(n);
    const units = [[1e9, "B", 1], [1e6, "M", 2], [1e3, "K", 2]];
    for (let i = 0; i < units.length; i++) {
      const [scale, suffix, digits] = units[i];
      if (Math.abs(v) >= scale) {
        let text = (v / scale).toFixed(digits);
        if (Math.abs(Number(text)) >= 1000 && i > 0) {
          const [s2, suf2, d2] = units[i - 1];
          text = (v / s2).toFixed(d2);
          return text + suf2;
        }
        return text + suffix;
      }
    }
    if (Math.abs(Math.round(v)) >= 1000) return (v / 1e3).toFixed(2) + "K";
    return String(Math.round(v));
  }

  /* 漲跌顯示：四捨五入到 0.00 時不顯示 -0.00，顏色中性。 */
  function changeDisplay(n, suffix = "") {
    if (!isFiniteNumber(n)) return { text: "未填寫", cls: "neutral", value: null };
    const rounded = Math.round(Number(n) * 100) / 100;
    if (rounded === 0) return { text: "0.00" + suffix, cls: "neutral", value: 0 };
    return {
      text: rounded.toLocaleString("en-US", {
        minimumFractionDigits: 2, maximumFractionDigits: 2,
      }) + suffix,
      cls: rounded > 0 ? "up" : "down",
      value: rounded,
    };
  }

  /* 美股交易時段判定（美東牆鐘）：weekday 0=日..6=六、minutes 當日分鐘。
     盤前 04:00-09:30、正規 09:30-收盤（提早收盤 13:00）、盤後至 20:00、
     Overnight 20:00-04:00（週日晚至週五凌晨）；週五晚至週日晚、假日休市。
     假日/提早收盤由呼叫端行事曆判定後傳入。 */
  function marketSession({ weekday, minutes, holiday = false, earlyClose = false } = {}) {
    const wd = Math.floor(Number(weekday));
    const mins = Number(minutes);
    const closed = { kind: "closed", label: holiday ? "休市（假日）" : "休市", short: "休市" };
    if (!Number.isFinite(wd) || !Number.isFinite(mins)) return closed;
    if (holiday) return closed;
    if (wd === 6) return closed; // 週六
    if (wd === 0 && mins < 1200) return closed; // 週日 20:00 前
    if (wd === 5 && mins >= 1200) return closed; // 週五 20:00 後
    const closeMins = earlyClose ? 13 * 60 : 16 * 60;
    if (mins >= 240 && mins < 570) {
      return { kind: "pre", label: earlyClose ? "盤前（今日提早收盤 13:00 ET）" : "盤前", short: "盤前" };
    }
    if (wd >= 1 && wd <= 5 && mins >= 570 && mins < closeMins) {
      return { kind: "regular", label: earlyClose ? "正規盤（提早收盤 13:00 ET）" : "正規盤", short: "RTH" };
    }
    if (wd >= 1 && wd <= 5 && mins >= closeMins && mins < 1200) {
      return { kind: "post", label: earlyClose ? "盤後（今日提早收盤）" : "盤後", short: "盤後" };
    }
    return { kind: "overnight", label: "Overnight", short: "Overnight" };
  }

  /* UTC 偏移標籤：-300 -> UTC-5、-240 -> UTC-4（夏令），含半小時偏移。 */
  function utcOffsetLabel(offsetMinutes) {
    const total = Math.round(Number(offsetMinutes));
    if (!Number.isFinite(total)) return "UTC";
    const sign = total < 0 ? "-" : "+";
    const abs = Math.abs(total);
    const h = Math.floor(abs / 60), m = abs % 60;
    return `UTC${sign}${h}${m ? ":" + String(m).padStart(2, "0") : ""}`;
  }

  /* 交易所顯示名正規化：Yahoo 代碼/全名 -> TradingView 式顯示；
     拿不到回「未填寫」不假造，未知值原樣顯示。 */
  function exchangeLabel(fullExchange, exchange) {
    const raw = String(fullExchange || exchange || "").trim();
    if (!raw) return "未填寫";
    const key = raw.toUpperCase().replace(/[^A-Z]/g, "");
    const map = {
      NASDAQGS: "NASDAQ", NASDAQGM: "NASDAQ", NASDAQCM: "NASDAQ",
      NASDAQ: "NASDAQ", NMS: "NASDAQ", NAS: "NASDAQ", XNAS: "NASDAQ",
      NYSE: "NYSE", NYQ: "NYSE", NYS: "NYSE", XNYS: "NYSE",
      NYSEARCA: "NYSE Arca", ARCA: "NYSE Arca", PCX: "NYSE Arca", XASE: "NYSE American",
      NYSEAMERICAN: "NYSE American", AMEX: "NYSE American", ASE: "NYSE American",
      CBOE: "CBOE", CXI: "CBOE", BATS: "Cboe BZX", IEX: "IEX",
    };
    return map[key] || raw;
  }

  /* 底部區間按鈕：週期比照 TradingView（6M 官方為 2 小時，本程式無此週期改用 4 小時）。 */
  const RANGE_PRESETS = [
    { id: "1D", interval: "1m", days: 1 },
    { id: "5D", interval: "5m", days: 5 },
    { id: "1M", interval: "30m", months: 1 },
    { id: "3M", interval: "60m", months: 3 },
    { id: "6M", interval: "4h", months: 6 },
    { id: "YTD", interval: "1d" },
    { id: "1Y", interval: "1d", months: 12 },
    { id: "5Y", interval: "1wk", months: 60 },
    { id: "All", interval: "1mo" },
  ];
  function rangePreset(id) {
    return RANGE_PRESETS.find((p) => p.id === id) || null;
  }
  /* 區間涵蓋的根數，依實際日期計算（提早收盤、假日、有無盤前盤後都正確）。
     times 為遞增 unix 秒；ymd(time) 回交易所當地 {y, mo, d}。 */
  function barsForRangePreset(id, times, ymd) {
    const preset = rangePreset(id);
    const n = times?.length || 0;
    if (!preset || !n) return null;
    if (id === "All") return n;
    const last = ymd(times[n - 1]);
    let inRange;
    if (preset.days) {
      const seen = new Set();
      inRange = (t) => {
        const p = ymd(t);
        seen.add(`${p.y}-${p.mo}-${p.d}`);
        return seen.size <= preset.days;
      };
    } else if (id === "YTD") {
      inRange = (t) => ymd(t).y === last.y;
    } else {
      const start = Date.UTC(last.y, last.mo - 1 - preset.months, last.d) / 1000;
      inRange = (t) => t >= start;
    }
    let bars = 0;
    while (bars < n && inRange(times[n - 1 - bars])) bars++;
    return Math.max(1, bars);
  }

  /* v0.1.6 表頭排序循環：手動→升冪→降冪→手動；換欄位從升冪開始。
     回 {sortKey, sortAsc}，sortKey=null 為手動順序。 */
  function nextSortState(current, key) {
    if (!current || current.sortKey !== key) return { sortKey: key, sortAsc: true };
    if (current.sortAsc) return { sortKey: key, sortAsc: false };
    return { sortKey: null, sortAsc: true };
  }

  /* 舊設定遷移，回新設定（v18）：
     v17 的圖上 MA 按鍵已移除，按下的週期改為一般 MA 指標；
     更舊的設定疊加線全關（v0.1.7 主圖簡化）。 */
  function migrateIndicatorSettings(saved, defaults) {
    if (!saved || typeof saved !== "object") return { ...defaults };
    const { ma_shown: shown, ...rest } = saved;
    const out = { ...defaults, ...rest, defaults_version: 18 };
    const version = Number(saved.defaults_version) || 0;
    if (version >= 18) return out;
    if (version === 17) {
      out.ma = Array.isArray(shown) && shown.length > 0;
      if (out.ma) out.ma_periods = [...shown].sort((a, b) => a - b);
      return out;
    }
    return { ...out, ma: false, ema: false, vwap: false, bollinger: false, envelope: true, volume: true };
  }
  /* 時間軸 tick 標籤：lightweight-charts tickMarkType 0=年 1=月 2=日 3=時 4=時分秒。
     日界/月界顯示日期（MM/DD），日內顯示 HH:MM；避免盤前盤後跨日時
     只剩 07:00/06:00 這類無日期標籤造成倒序感。 */
  function tickLabel(parts, tickMarkType, intraday) {
    if (!parts) return "";
    if (tickMarkType !== null && tickMarkType !== undefined && Number(tickMarkType) <= 2) {
      return `${parts.mo}/${parts.d}`;
    }
    return intraday ? `${parts.h}:${parts.mi}` : `${parts.mo}/${parts.d}`;
  }
  return {
    isFiniteNumber, clampNum, bandFillSegments, rangeInfo, rangePosition,
    sanitizeGridPair, dropdownPosition, ensurePngFilename,
    capSubpaneHeights, visibleRangeFor, isRangeSane, axisWidthForLabels,
    axisWidthFromMeasured, logoRetryDelayMs, edgeScrollDelta, replayRangeFor,
    drawingVisibleInReplay, leftScaleVisible,
    BOOKMARK_CYCLE, nextBookmark, moveVisible, reorderVisible, compactVolume, nextSortState,
    changeDisplay, marketSession, utcOffsetLabel, exchangeLabel,
    RANGE_PRESETS, rangePreset, barsForRangePreset,
    migrateIndicatorSettings, tickLabel,
  };
});
