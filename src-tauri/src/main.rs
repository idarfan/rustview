#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rustview_core::bundle::{build_bundle, infer_interval, is_intraday_interval};
use rustview_core::db::{Alert, Db, Drawing, FINNHUB_KEY_SETTING};
use rustview_core::finnhub;
use rustview_core::indicators::heikin_ashi;
use rustview_core::logo::{self, LogoResult};
use rustview_core::models::{
    Candle, IndicatorBundle, IndicatorSettings, Quote, SearchHit, SymbolMeta,
};
use rustview_core::rating::{technical_rating_for, TechnicalRating};
use rustview_core::yahoo;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{Manager, State};

/// DB 開啟失敗時視窗照開：db 為 None、db_error 保存原因，
/// 所有 DB command 回傳該錯誤讓前端 toast，不 panic、不無聲失敗。
struct AppState {
    db: Arc<Mutex<Option<Db>>>,
    db_error: Option<String>,
}

type CmdResult<T> = Result<T, String>;

fn err<T>(e: anyhow::Error) -> CmdResult<T> {
    Err(format!("{e:#}"))
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 指令參數上限（防前端異常輸入造成大量運算/記憶體膨脹）
const MAX_CANDLES: usize = 20_000;
const MAX_DAILY_CANDLES: usize = 5_000;
const MAX_QUOTE_SYMBOLS: usize = 200;
const MAX_SEARCH_QUERY_CHARS: usize = 64;
const MAX_SCREENSHOT_BYTES: usize = 10_000_000;

fn validate_settings(settings: &IndicatorSettings) -> CmdResult<()> {
    for periods in [&settings.ma_periods, &settings.ema_periods] {
        if periods.len() > 20 || periods.iter().any(|p| *p == 0 || *p > 1000) {
            return Err("指標週期清單不合法（至多 20 個、每個 1-1000）".to_string());
        }
    }
    if settings.bollinger_period == 0 || settings.bollinger_period > 1000 {
        return Err("布林通道週期須為 1-1000".to_string());
    }
    if settings.envelope_period == 0 || settings.envelope_period > 1000 {
        return Err("包絡線週期須為 1-1000".to_string());
    }
    if !settings.bollinger_mult.is_finite() || !(0.0..=10.0).contains(&settings.bollinger_mult) {
        return Err("布林通道倍數須為 0-10 的有限數".to_string());
    }
    if !settings.envelope_pct.is_finite() || !(0.0..=50.0).contains(&settings.envelope_pct) {
        return Err("包絡線百分比須為 0-50 的有限數".to_string());
    }
    Ok(())
}

fn validate_candles(candles: &[Candle], max: usize, label: &str) -> CmdResult<()> {
    if candles.len() > max {
        return Err(format!("{label}數量過多（{}，上限 {max}）", candles.len()));
    }
    for c in candles {
        if ![c.open, c.high, c.low, c.close]
            .iter()
            .all(|v| v.is_finite())
            || c.volume.is_some_and(|v| !v.is_finite() || v < 0.0)
        {
            return Err(format!("{label}含非有限或負成交量數值（time={}）", c.time));
        }
    }
    Ok(())
}

fn validate_symbol_arg(symbol: &str) -> CmdResult<String> {
    let symbol = yahoo::normalize_symbol(symbol);
    rustview_core::db::validate_symbol(&symbol).map_err(|e| format!("{e:#}"))?;
    Ok(symbol)
}

macro_rules! db_cmd {
    ($state:expr, $body:expr) => {{
        let guard = $state.db.lock().map_err(|_| "資料庫鎖定失敗".to_string())?;
        match guard.as_ref() {
            Some(db) => match $body(db) {
                Ok(v) => Ok(v),
                Err(e) => err(e),
            },
            None => Err($state
                .db_error
                .clone()
                .unwrap_or_else(|| "資料庫未開啟".to_string())),
        }
    }};
}

#[derive(Serialize)]
struct ChartResponse {
    meta: SymbolMeta,
    candles: Vec<Candle>,
    ha_candles: Vec<Candle>,
    interval: String,
    bundle: IndicatorBundle,
    rating: TechnicalRating,
    /// 分鐘/4h 另外抓的日線（樞軸基準；前端 analyze 可回傳作 dailyCandles）
    daily_candles: Vec<Candle>,
    daily_error: Option<String>,
    cleaned_clamped: usize,
    cleaned_dropped: usize,
    cleaned_unknown_volume: usize,
    cleaned_note: Option<String>,
    dropped_null_candles: usize,
}

#[derive(Serialize)]
struct AnalyzeResponse {
    bundle: IndicatorBundle,
    rating: TechnicalRating,
}

#[tauri::command]
async fn fetch_chart(
    symbol: String,
    interval: String,
    pre_post: bool,
    settings: IndicatorSettings,
) -> CmdResult<ChartResponse> {
    let symbol = validate_symbol_arg(&symbol)?;
    if yahoo::interval_range(&interval).is_none() {
        return Err(format!("不支援的週期：{interval}"));
    }
    validate_settings(&settings)?;
    tauri::async_runtime::spawn_blocking(move || {
        let data =
            yahoo::fetch_chart(&symbol, &interval, pre_post).map_err(|e| format!("{e:#}"))?;
        let bundle = build_bundle(&data.candles, &settings, &interval);
        // 分鐘/4h 樞軸用另外抓的日線（抓取失敗時 daily_candles 為空，
        // Some(&[]) 明示不可用 → 樞軸資料不足，不以盤中資料推算冒充）
        let daily_arg: Option<&[Candle]> = if is_intraday_interval(&interval) {
            Some(&data.daily_candles)
        } else {
            None
        };
        let mut rating = technical_rating_for(&data.candles, &interval, daily_arg);
        if let Some(e) = &data.daily_error {
            rating.pivot_note = format!("樞軸資料不足：日線抓取失敗（{e}）");
            rating.pivots.clear();
            rating.pivot_basis_time = None;
        }
        Ok(ChartResponse {
            ha_candles: heikin_ashi(&data.candles),
            meta: data.meta,
            candles: data.candles,
            interval: data.interval,
            bundle,
            rating,
            daily_candles: data.daily_candles,
            daily_error: data.daily_error,
            cleaned_clamped: data.cleaned_clamped,
            cleaned_dropped: data.cleaned_dropped,
            cleaned_unknown_volume: data.cleaned_unknown_volume,
            cleaned_note: data.cleaned_note,
            dropped_null_candles: data.dropped_null_candles,
        })
    })
    .await
    .map_err(|e| format!("背景工作失敗：{e}"))?
}

/// 回放/改指標設定時，用既有 K 線（可截斷）重算指標與儀表，不重抓網路。
/// - `interval`：前端傳入的週期；未傳時由 K 線間距推測（只分盤中/日線以上）。
/// - `daily_candles`：可選的日線（fetch_chart 回應的 daily_candles）；
///   未傳時樞軸基準由截斷後盤中資料依美東日期推算日線（以截斷資料為準）。
/// - `replay`：true 時 daily_candles 以最後一根（截斷點）時間過濾，樞軸不看未來。
/// - `gmtoffset`：舊版前端相容參數，現已不用（美東換算含 DST），可省略。
#[tauri::command]
async fn analyze(
    candles: Vec<Candle>,
    settings: IndicatorSettings,
    gmtoffset: Option<i64>,
    interval: Option<String>,
    daily_candles: Option<Vec<Candle>>,
    replay: Option<bool>,
) -> CmdResult<AnalyzeResponse> {
    let _ = gmtoffset;
    validate_candles(&candles, MAX_CANDLES, "K 線")?;
    if let Some(daily) = &daily_candles {
        validate_candles(daily, MAX_DAILY_CANDLES, "日線")?;
    }
    if interval.as_ref().is_some_and(|i| i.chars().count() > 8) {
        return Err("週期參數過長".to_string());
    }
    validate_settings(&settings)?;
    tauri::async_runtime::spawn_blocking(move || {
        let interval = interval
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| infer_interval(&candles).to_string());
        let replay = replay.unwrap_or(false);
        let last_time = candles.last().map(|c| c.time);
        let daily_filtered: Option<Vec<Candle>> = daily_candles.map(|daily| {
            if replay {
                let cutoff = last_time.unwrap_or(i64::MAX);
                daily.into_iter().filter(|c| c.time <= cutoff).collect()
            } else {
                daily
            }
        });
        AnalyzeResponse {
            bundle: build_bundle(&candles, &settings, &interval),
            rating: technical_rating_for(&candles, &interval, daily_filtered.as_deref()),
        }
    })
    .await
    .map_err(|e| format!("背景工作失敗：{e}"))
}

#[derive(Serialize)]
struct QuotesResponse {
    quotes: Vec<Quote>,
    /// 即時來源的問題（金鑰失效、超額）；報價本身已由 Yahoo 補上
    notice: Option<String>,
}

#[tauri::command]
async fn fetch_quotes(
    state: State<'_, AppState>,
    symbols: Vec<String>,
) -> CmdResult<QuotesResponse> {
    if symbols.len() > MAX_QUOTE_SYMBOLS {
        return Err(format!(
            "報價代號過多（{}，上限 {MAX_QUOTE_SYMBOLS}）",
            symbols.len()
        ));
    }
    if symbols.iter().any(|s| s.chars().count() > 32) {
        return Err("報價代號過長（上限 32 字元）".to_string());
    }
    // 讀不到金鑰（資料庫未開啟等）就只用 Yahoo
    let key = state
        .db
        .lock()
        .ok()
        .and_then(|g| g.as_ref().and_then(|db| db.finnhub_key().ok().flatten()));
    tauri::async_runtime::spawn_blocking(move || {
        let (quotes, notice) =
            finnhub::fetch_quotes(key.as_deref(), &symbols).map_err(|e| format!("{e:#}"))?;
        Ok(QuotesResponse { quotes, notice })
    })
    .await
    .map_err(|e| format!("背景工作失敗：{e}"))?
}

/// 是否已設定 Finnhub 金鑰（金鑰內容不回傳前端）
#[tauri::command]
fn finnhub_key_status(state: State<AppState>) -> CmdResult<bool> {
    db_cmd!(state, |db: &Db| db.finnhub_key()).map(|k| k.is_some())
}

/// 驗證並儲存 Finnhub 金鑰；空字串 = 移除
#[tauri::command]
async fn finnhub_key_set(state: State<'_, AppState>, key: String) -> CmdResult<bool> {
    let key = key.trim().to_string();
    if !key.is_empty() {
        let candidate = key.clone();
        tauri::async_runtime::spawn_blocking(move || {
            finnhub::check_key(&candidate).map_err(|e| format!("{e:#}"))
        })
        .await
        .map_err(|e| format!("背景工作失敗：{e}"))??;
    }
    let value = (!key.is_empty()).then_some(key.as_str());
    db_cmd!(state, |db: &Db| db.set_finnhub_key(value)).map(|()| value.is_some())
}

#[tauri::command]
async fn search_symbols(query: String) -> CmdResult<Vec<SearchHit>> {
    if query.chars().count() > MAX_SEARCH_QUERY_CHARS {
        return Err(format!(
            "搜尋字串過長（上限 {MAX_SEARCH_QUERY_CHARS} 字元）"
        ));
    }
    tauri::async_runtime::spawn_blocking(move || {
        yahoo::search_symbols(&query).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| format!("背景工作失敗：{e}"))?
}

/// 公司 logo：先查本機快取（SQLite symbol_logos），未命中才連 TradingView
/// 查 logoid + 抓 SVG 並寫回快取；前端 fallback 首字母色塊。
/// - 成功快取 TTL 30 天，命中前重驗 SVG 格式（壞快取視為未命中重抓）；
///   過期重抓失敗時暫用舊圖並以 warning 明示，不覆寫舊快取。
/// - 確定查無負快取 1 小時；暫時錯誤（網路/HTTP/格式）不寫負快取，
///   回 retryable=true 供前端 session 內退避重試（v0.1.4 icon 一個不能少）。
/// - 快取讀寫失敗不吞：以 LogoResult.warning 回傳前端明示。
/// - 網路抓取並行（每批 8 檔），symbols 上限 500。
#[tauri::command]
async fn fetch_logos(
    state: State<'_, AppState>,
    symbols: Vec<String>,
) -> CmdResult<Vec<LogoResult>> {
    if symbols.len() > logo::LOGO_MAX_SYMBOLS {
        return Err(format!(
            "logo 代號過多（{}，上限 {}）",
            symbols.len(),
            logo::LOGO_MAX_SYMBOLS
        ));
    }
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || {
        let now = now_unix();
        // 1) 去重 + 驗證 + 快取查詢（短暫持鎖），收集需網路抓取者
        struct Pending {
            idx: usize,
            symbol: String,
            /// 過期但格式有效的舊快取（重抓失敗時暫用）
            stale: Option<(Option<String>, String)>,
            warning: Option<String>,
        }
        let mut slots: Vec<Option<LogoResult>> = Vec::new();
        let mut pending: Vec<Pending> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for raw in &symbols {
            let symbol = yahoo::normalize_symbol(raw);
            if !seen.insert(symbol.clone()) {
                continue;
            }
            let idx = slots.len();
            slots.push(None);
            if let Err(e) = rustview_core::db::validate_symbol(&symbol) {
                slots[idx] = Some(LogoResult {
                    symbol,
                    logoid: None,
                    data_uri: None,
                    error: Some(format!("{e:#}")),
                    warning: None,
                    retryable: false,
                    not_found: false,
                });
                continue;
            }
            let mut warning: Option<String> = None;
            let cached = {
                match db.lock() {
                    Ok(guard) => match guard.as_ref() {
                        Some(db) => match db.logo_get(&symbol) {
                            Ok(entry) => entry,
                            Err(e) => {
                                warning = Some(format!("logo 快取讀取失敗，改為重新抓取：{e:#}"));
                                None
                            }
                        },
                        None => {
                            warning = Some("資料庫未開啟，logo 未使用快取".to_string());
                            None
                        }
                    },
                    Err(_) => {
                        warning = Some("資料庫鎖定失敗，logo 未使用快取".to_string());
                        None
                    }
                }
            };
            let mut stale = None;
            if let Some(entry) = &cached {
                match logo::decide_logo_cache(
                    entry.logoid.as_deref(),
                    entry.svg.as_deref(),
                    entry.fetched_at,
                    entry.error.as_deref(),
                    now,
                ) {
                    logo::LogoCacheDecision::Hit { logoid, svg } => {
                        slots[idx] = Some(LogoResult {
                            symbol: symbol.clone(),
                            logoid,
                            data_uri: Some(logo::svg_data_uri(&svg)),
                            error: None,
                            warning,
                            retryable: false,
                            not_found: false,
                        });
                        continue;
                    }
                    logo::LogoCacheDecision::MissFresh { logoid, error } => {
                        slots[idx] = Some(LogoResult {
                            symbol: symbol.clone(),
                            logoid,
                            data_uri: None,
                            error: error.or_else(|| Some("查無公司 logo".to_string())),
                            warning,
                            retryable: false,
                            not_found: true,
                        });
                        continue;
                    }
                    logo::LogoCacheDecision::Refetch {
                        stale: s,
                        warning: w,
                    } => {
                        stale = s;
                        if let Some(w) = w {
                            warning = Some(join_warning(warning, &w));
                        }
                    }
                }
            }
            pending.push(Pending {
                idx,
                symbol,
                stale,
                warning,
            });
        }
        // 2) 網路並行抓取（每批 8 檔，鎖外）
        // (logoid, svg) 或 (錯誤訊息, 是否確定查無)
        type LogoFetchResult = Result<(String, String), (String, bool)>;
        type FetchOutcome = (usize, LogoFetchResult);
        let mut fetched: Vec<FetchOutcome> = Vec::new();
        for batch in pending.chunks(8) {
            let batch_results: Vec<FetchOutcome> = std::thread::scope(|scope| {
                let handles: Vec<_> = batch
                    .iter()
                    .map(|item| {
                        scope.spawn(|| {
                            let result = (|| {
                                // Ok(None) = 確定查無（not_found）；Err = 暫時錯誤可重試
                                let logoid = logo::fetch_logoid(&item.symbol)
                                    .map_err(|e| (format!("{e:#}"), false))?
                                    .ok_or_else(|| {
                                        ("查無公司 logo（無符合的美股上市）".to_string(), true)
                                    })?;
                                let svg = logo::fetch_svg(&logoid)
                                    .map_err(|e| (format!("{e:#}"), false))?;
                                Ok((logoid, svg))
                            })();
                            (item.idx, result)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join().unwrap_or_else(|_| {
                            (usize::MAX, Err(("logo 抓取執行緒失敗".to_string(), false)))
                        })
                    })
                    .collect()
            });
            fetched.extend(batch_results);
        }
        // 3) 寫回快取（失敗以 warning 明示，不吞）並組裝結果
        let fetched_map: std::collections::HashMap<usize, LogoFetchResult> =
            fetched.into_iter().collect();
        for item in pending {
            let mut warning = item.warning;
            let result = fetched_map
                .get(&item.idx)
                .cloned()
                .unwrap_or_else(|| Err(("logo 抓取未執行".to_string(), false)));
            let logo_result = match result {
                Ok((logoid, svg)) => {
                    let uri = logo::svg_data_uri(&svg);
                    if let Err(e) =
                        write_logo_cache(&db, &item.symbol, Some(&logoid), Some(&svg), now, None)
                    {
                        warning = Some(join_warning(warning, &e));
                    }
                    LogoResult {
                        symbol: item.symbol,
                        logoid: Some(logoid),
                        data_uri: Some(uri),
                        error: None,
                        warning,
                        retryable: false,
                        not_found: false,
                    }
                }
                Err((e, not_found)) => match item.stale {
                    // 過期舊圖暫用：不覆寫快取（保留舊圖與原時間）；暫時錯誤
                    // 標 retryable 供前端退避重抓，確定查無則保留舊圖不重試
                    Some((logoid, svg)) => LogoResult {
                        symbol: item.symbol,
                        logoid,
                        data_uri: Some(logo::svg_data_uri(&svg)),
                        error: None,
                        warning: Some(join_warning(
                            warning,
                            &format!("logo 快取已過期且重新抓取失敗，暫用舊 logo：{e}"),
                        )),
                        retryable: !not_found,
                        not_found,
                    },
                    None => {
                        // 只有確定查無才寫負快取（1 小時）；暫時錯誤不寫，
                        // 否則斷網一次就被擋 24 小時（v0.1.3 殘餘）
                        if not_found {
                            if let Err(we) =
                                write_logo_cache(&db, &item.symbol, None, None, now, Some(&e))
                            {
                                warning = Some(join_warning(warning, &we));
                            }
                        }
                        LogoResult {
                            symbol: item.symbol,
                            logoid: None,
                            data_uri: None,
                            error: Some(e),
                            warning,
                            retryable: !not_found,
                            not_found,
                        }
                    }
                },
            };
            slots[item.idx] = Some(logo_result);
        }
        Ok(slots.into_iter().flatten().collect())
    })
    .await
    .map_err(|e| format!("背景工作失敗：{e}"))?
}

fn join_warning(existing: Option<String>, extra: &str) -> String {
    match existing {
        Some(w) => format!("{w}；{extra}"),
        None => extra.to_string(),
    }
}

/// 寫 logo 快取；DB 未開啟/鎖定/寫入失敗回 Err 字串供 warning 明示（不吞）。
fn write_logo_cache(
    db: &Arc<Mutex<Option<Db>>>,
    symbol: &str,
    logoid: Option<&str>,
    svg: Option<&str>,
    now: i64,
    error: Option<&str>,
) -> Result<(), String> {
    let guard = db
        .lock()
        .map_err(|_| "logo 快取寫入失敗：資料庫鎖定失敗".to_string())?;
    match guard.as_ref() {
        Some(db) => db
            .logo_put(symbol, logoid, svg, now, error)
            .map_err(|e| format!("logo 快取寫入失敗：{e:#}")),
        None => Err("logo 快取未寫入：資料庫未開啟".to_string()),
    }
}

/// 除息資訊：SQLite 快取 24 小時，未命中才抓 Yahoo events=div。
/// 無配息回 has_dividend=false；抓取失敗回 Err（前端分開明示）。
#[tauri::command]
async fn fetch_dividend(
    state: State<'_, AppState>,
    symbol: String,
) -> CmdResult<rustview_core::dividend::DividendInfo> {
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || {
        let symbol = yahoo::normalize_symbol(&symbol);
        rustview_core::db::validate_symbol(&symbol).map_err(|e| format!("{e:#}"))?;
        let now = now_unix();
        let mut cache_warning: Option<String> = None;
        {
            match db.lock() {
                Ok(guard) => {
                    if let Some(db) = guard.as_ref() {
                        match db.dividend_get(&symbol) {
                            Ok(Some((json, fetched_at))) if now - fetched_at < 86_400 => {
                                match serde_json::from_str(&json) {
                                    Ok(info) => return Ok(info),
                                    Err(e) => {
                                        cache_warning =
                                            Some(format!("除息快取內容異常，重新抓取：{e}"))
                                    }
                                }
                            }
                            Ok(_) => {}
                            Err(e) => {
                                cache_warning = Some(format!("除息快取讀取失敗，重新抓取：{e:#}"))
                            }
                        }
                    }
                }
                Err(_) => cache_warning = Some("資料庫鎖定失敗，除息未使用快取".to_string()),
            }
        }
        let mut info =
            rustview_core::dividend::fetch_dividend(&symbol).map_err(|e| format!("{e:#}"))?;
        // 快取寫入失敗不吞：併入 note 明示
        let write_result = serde_json::to_string(&info)
            .map_err(|e| format!("除息快取序列化失敗：{e}"))
            .and_then(|json| {
                let guard = db
                    .lock()
                    .map_err(|_| "除息快取寫入失敗：資料庫鎖定失敗".to_string())?;
                match guard.as_ref() {
                    Some(db) => db
                        .dividend_put(&symbol, &json, now)
                        .map_err(|e| format!("除息快取寫入失敗：{e:#}")),
                    None => Err("除息快取未寫入：資料庫未開啟".to_string()),
                }
            });
        if let Err(e) = write_result {
            cache_warning = Some(join_warning(cache_warning, &e));
        }
        if let Some(w) = cache_warning {
            info.note = Some(join_warning(info.note, &w));
        }
        Ok(info)
    })
    .await
    .map_err(|e| format!("背景工作失敗：{e}"))?
}

#[tauri::command]
fn get_setting(state: State<AppState>, key: String) -> CmdResult<Option<String>> {
    if key.trim().eq_ignore_ascii_case(FINNHUB_KEY_SETTING) {
        return Err("此設定不可讀取".to_string());
    }
    db_cmd!(state, |db: &Db| db.get_setting(&key))
}

#[tauri::command]
fn set_setting(state: State<AppState>, key: String, value: String) -> CmdResult<()> {
    db_cmd!(state, |db: &Db| db.set_setting(&key, &value))
}

#[tauri::command]
fn watchlist_list(state: State<AppState>) -> CmdResult<Vec<String>> {
    db_cmd!(state, |db: &Db| db.watchlist())
}

#[tauri::command]
fn watchlist_add(state: State<AppState>, symbol: String) -> CmdResult<Vec<String>> {
    let symbol = yahoo::normalize_symbol(&symbol);
    db_cmd!(state, |db: &Db| db.watchlist_add(&symbol))
}

#[tauri::command]
fn watchlist_remove(state: State<AppState>, symbol: String) -> CmdResult<Vec<String>> {
    let symbol = yahoo::normalize_symbol(&symbol);
    db_cmd!(state, |db: &Db| db.watchlist_remove(&symbol))
}

/// v0.1.2：本次開啟遷移救回的舊表代號（介面 toast 明示；無救回回空清單）
#[tauri::command]
fn watchlist_recovery_notice(state: State<AppState>) -> CmdResult<Vec<String>> {
    db_cmd!(state, |db: &Db| Ok::<Vec<String>, anyhow::Error>(
        db.1.clone()
    ))
}

#[tauri::command]
fn watchlists_list(state: State<AppState>) -> CmdResult<Vec<rustview_core::db::WatchlistInfo>> {
    db_cmd!(state, |db: &Db| db.watchlists())
}

#[tauri::command]
fn watchlist_create(
    state: State<AppState>,
    name: String,
) -> CmdResult<rustview_core::db::WatchlistInfo> {
    db_cmd!(state, |db: &Db| db.watchlist_create(&name))
}

#[tauri::command]
fn watchlist_rename(state: State<AppState>, id: i64, name: String) -> CmdResult<()> {
    db_cmd!(state, |db: &Db| db.watchlist_rename(id, &name))
}

#[tauri::command]
fn watchlist_delete_list(state: State<AppState>, id: i64) -> CmdResult<()> {
    db_cmd!(state, |db: &Db| db.watchlist_delete_list(id))
}

#[tauri::command]
fn watchlist_add_to(
    state: State<AppState>,
    list_id: i64,
    symbol: String,
) -> CmdResult<Vec<String>> {
    let symbol = yahoo::normalize_symbol(&symbol);
    db_cmd!(state, |db: &Db| db.watchlist_add_to(list_id, &symbol))
}

#[tauri::command]
fn watchlist_remove_from(
    state: State<AppState>,
    list_id: i64,
    symbol: String,
) -> CmdResult<Vec<String>> {
    let symbol = yahoo::normalize_symbol(&symbol);
    db_cmd!(state, |db: &Db| db.watchlist_remove_from(list_id, &symbol))
}

#[tauri::command]
fn watchlist_set_bookmark(
    state: State<AppState>,
    list_id: i64,
    symbol: String,
    color: String,
) -> CmdResult<std::collections::BTreeMap<String, String>> {
    let symbol = yahoo::normalize_symbol(&symbol);
    db_cmd!(state, |db: &Db| db
        .watchlist_set_bookmark(list_id, &symbol, &color))
}

#[tauri::command]
fn watchlist_reorder(
    state: State<AppState>,
    list_id: i64,
    symbols: Vec<String>,
) -> CmdResult<Vec<String>> {
    db_cmd!(state, |db: &Db| db.watchlist_reorder(list_id, &symbols))
}

#[tauri::command]
fn drawings_list(state: State<AppState>, symbol: String) -> CmdResult<Vec<Drawing>> {
    db_cmd!(state, |db: &Db| db.drawings(&symbol))
}

#[tauri::command]
fn drawing_add(
    state: State<AppState>,
    symbol: String,
    kind: String,
    points: String,
    color: String,
) -> CmdResult<Drawing> {
    db_cmd!(state, |db: &Db| db
        .drawing_add(&symbol, &kind, &points, &color))
}

#[tauri::command]
fn drawing_delete(state: State<AppState>, id: i64) -> CmdResult<()> {
    db_cmd!(state, |db: &Db| db.drawing_delete(id))
}

#[tauri::command]
fn drawings_clear(state: State<AppState>, symbol: String) -> CmdResult<()> {
    db_cmd!(state, |db: &Db| db.drawings_clear(&symbol))
}

#[derive(serde::Deserialize)]
struct DrawingItem {
    kind: String,
    points: String,
    color: String,
}

#[tauri::command]
fn drawings_replace(
    state: State<AppState>,
    symbol: String,
    items: Vec<DrawingItem>,
) -> CmdResult<Vec<Drawing>> {
    if items.len() > 500 {
        return Err(format!("畫線數量過多（{}，上限 500）", items.len()));
    }
    let tuples: Vec<(String, String, String)> = items
        .into_iter()
        .map(|i| (i.kind, i.points, i.color))
        .collect();
    db_cmd!(state, |db: &Db| db.drawings_replace(&symbol, &tuples))
}

#[tauri::command]
fn alerts_list(state: State<AppState>) -> CmdResult<Vec<Alert>> {
    db_cmd!(state, |db: &Db| db.alerts())
}

#[tauri::command]
fn alert_add(
    state: State<AppState>,
    symbol: String,
    direction: String,
    price: f64,
) -> CmdResult<Alert> {
    let symbol = yahoo::normalize_symbol(&symbol);
    db_cmd!(state, |db: &Db| db.alert_add(
        &symbol,
        &direction,
        price,
        now_unix()
    ))
}

#[tauri::command]
fn alert_delete(state: State<AppState>, id: i64) -> CmdResult<()> {
    db_cmd!(state, |db: &Db| db.alert_delete(id))
}

#[tauri::command]
fn alert_trigger(state: State<AppState>, id: i64) -> CmdResult<()> {
    db_cmd!(state, |db: &Db| db.alert_trigger(id, now_unix()))
}

#[tauri::command]
fn layout_save(state: State<AppState>, name: String, data: String) -> CmdResult<()> {
    db_cmd!(state, |db: &Db| db.layout_save(&name, &data))
}

#[tauri::command]
fn layout_load(state: State<AppState>, name: String) -> CmdResult<Option<String>> {
    db_cmd!(state, |db: &Db| db.layout_load(&name))
}

#[tauri::command]
fn layout_list(state: State<AppState>) -> CmdResult<Vec<String>> {
    db_cmd!(state, |db: &Db| db.layout_list())
}

#[tauri::command]
fn layout_delete(state: State<AppState>, name: String) -> CmdResult<()> {
    db_cmd!(state, |db: &Db| db.layout_delete(&name))
}

/// 手寫 base64 解碼（標準字母表，容忍空白與缺 padding），避免新增依賴。
fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    fn val(b: u8) -> Result<u32, String> {
        match b {
            b'A'..=b'Z' => Ok((b - b'A') as u32),
            b'a'..=b'z' => Ok((b - b'a' + 26) as u32),
            b'0'..=b'9' => Ok((b - b'0' + 52) as u32),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("base64 含非法字元：{}", b as char)),
        }
    }
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    if bytes.len() % 4 == 1 {
        return Err("base64 長度不合法".to_string());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3 + 3);
    for chunk in bytes.chunks(4) {
        let mut acc: u32 = 0;
        for (i, b) in chunk.iter().enumerate() {
            acc |= val(*b)? << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Ok(out)
}

/// Windows 保留裝置名（不分大小寫、含帶副檔名形式如 CON.png）
fn is_windows_reserved(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper[3..].chars().all(|c| c.is_ascii_digit() && c != '0'))
}

/// 檔名消毒：只取檔名部分、只留英數與 - _ .，去掉開頭的點（擋 .. 路徑穿越）、
/// 去掉尾端點/空白，副檔名強制 .png（其他副檔名取代），Windows 保留名
/// 加 -screenshot 後綴；消毒後為空用 screenshot.png。
fn sanitize_filename(filename: &str) -> String {
    let base = Path::new(filename)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cleaned: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    let cleaned = cleaned.trim_matches(|c| c == '.' || c == ' ').to_string();
    // 強制 .png：去掉既有副檔名（最後一個點之後），只留主檔名
    let stem = match cleaned.rsplit_once('.') {
        Some((stem, _ext)) if !stem.is_empty() => stem.trim_end_matches('.').to_string(),
        _ => cleaned,
    };
    let stem = if stem.is_empty() {
        "screenshot".to_string()
    } else if is_windows_reserved(&stem) {
        format!("{stem}-screenshot")
    } else {
        stem
    };
    // 主檔名長度上限（避免超長檔名寫入失敗）
    let stem: String = stem.chars().take(100).collect();
    format!("{stem}.png")
}

/// PNG magic bytes 驗證（89 50 4E 47 0D 0A 1A 0A）
fn validate_png(bytes: &[u8]) -> Result<(), String> {
    const PNG_MAGIC: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err(format!(
            "截圖資料過大（{} bytes，上限 {MAX_SCREENSHOT_BYTES}）",
            bytes.len()
        ));
    }
    if bytes.len() < PNG_MAGIC.len() || bytes[..PNG_MAGIC.len()] != PNG_MAGIC {
        return Err("截圖資料不是 PNG 格式，拒絕存檔".to_string());
    }
    Ok(())
}

/// 寫入截圖：同名以 -1、-2… 避開，create_new 原子建立不靜默覆蓋舊檔。
fn write_screenshot(dir: &Path, filename: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("建立資料夾失敗 {}：{e}", dir.display()))?;
    let (stem, ext) = match filename.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (filename.to_string(), String::new()),
    };
    for i in 0..1000 {
        let name = if i == 0 {
            filename.to_string()
        } else {
            format!("{stem}-{i}{ext}")
        };
        let path = dir.join(&name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                file.write_all(bytes)
                    .map_err(|e| format!("寫入截圖失敗 {}：{e}", path.display()))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("寫入截圖失敗 {}：{e}", path.display())),
        }
    }
    Err(format!("截圖同名檔案過多，無法避開：{filename}"))
}

/// 前端截圖（data URL）存到下載資料夾；下載資料夾不可用/寫入失敗時退回
/// app data 資料夾，回傳完整路徑明示實際位置。失敗回 Err 讓前端 toast。
/// 後端強制驗證：data URL 須為 image/png、內容須 PNG magic、大小上限、
/// 檔名強制 .png + 保留名處理 + 同名不覆蓋。
#[tauri::command]
fn save_screenshot(app: tauri::AppHandle, filename: String, data_url: String) -> CmdResult<String> {
    if data_url.len() > MAX_SCREENSHOT_BYTES * 4 / 3 + 1024 {
        return Err("截圖資料過大，拒絕存檔".to_string());
    }
    if filename.chars().count() > 255 {
        return Err("截圖檔名過長（上限 255 字元）".to_string());
    }
    let b64 = match data_url.strip_prefix("data:") {
        Some(rest) => {
            let (mime, data) = rest
                .split_once(',')
                .ok_or_else(|| "截圖 data URL 格式不合法".to_string())?;
            if !mime.eq_ignore_ascii_case("image/png;base64")
                && !mime.eq_ignore_ascii_case("image/png")
            {
                return Err(format!("截圖格式須為 PNG，收到 data:{mime}"));
            }
            data
        }
        None => data_url.as_str(),
    };
    let bytes = decode_base64(b64)?;
    validate_png(&bytes)?;
    let filename = sanitize_filename(&filename);
    let mut errors: Vec<String> = Vec::new();
    if let Ok(dir) = app.path().download_dir() {
        match write_screenshot(&dir, &filename, &bytes) {
            Ok(path) => return Ok(path.to_string_lossy().into_owned()),
            Err(e) => errors.push(e),
        }
    } else {
        errors.push("無法取得下載資料夾路徑".to_string());
    }
    let dir = app.path().app_data_dir().map_err(|e| {
        format!(
            "截圖儲存失敗：{}；app data 資料夾也無法取得：{e}",
            errors.join("；")
        )
    })?;
    match write_screenshot(&dir, &filename, &bytes) {
        Ok(path) => Ok(path.to_string_lossy().into_owned()),
        Err(e) => Err(format!("截圖儲存失敗：{}；{e}", errors.join("；"))),
    }
}

fn main() {
    let result = tauri::Builder::default()
        .setup(|app| {
            // DB 開啟失敗不擋視窗：保存錯誤，DB command 回傳給前端 toast
            let (db, db_error) = match app.path().app_data_dir() {
                Ok(dir) => match Db::open(&dir.join("rustview.db")) {
                    Ok(db) => (Some(db), None),
                    Err(e) => (
                        None,
                        Some(format!(
                            "資料庫開啟失敗（{}）：{e:#}。Watch List/畫線/提醒/版面暫時無法使用。",
                            dir.join("rustview.db").display()
                        )),
                    ),
                },
                Err(e) => (
                    None,
                    Some(format!(
                        "無法取得 app data 資料夾，資料庫未開啟：{e}。Watch List/畫線/提醒/版面暫時無法使用。"
                    )),
                ),
            };
            if let Some(e) = &db_error {
                eprintln!("RustView: {e}");
            }
            app.manage(AppState {
                db: Arc::new(Mutex::new(db)),
                db_error,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            fetch_chart,
            analyze,
            fetch_quotes,
            finnhub_key_status,
            finnhub_key_set,
            search_symbols,
            fetch_logos,
            fetch_dividend,
            get_setting,
            set_setting,
            watchlist_list,
            watchlist_add,
            watchlist_remove,
            watchlists_list,
            watchlist_recovery_notice,
            watchlist_create,
            watchlist_rename,
            watchlist_delete_list,
            watchlist_add_to,
            watchlist_remove_from,
            watchlist_set_bookmark,
            watchlist_reorder,
            drawings_list,
            drawing_add,
            drawing_delete,
            drawings_clear,
            drawings_replace,
            alerts_list,
            alert_add,
            alert_delete,
            alert_trigger,
            layout_save,
            layout_load,
            layout_list,
            layout_delete,
            save_screenshot
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("RustView 啟動失敗：{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        decode_base64, sanitize_filename, validate_candles, validate_png, validate_settings,
        write_screenshot,
    };
    use rustview_core::models::{Candle, IndicatorSettings};

    #[test]
    fn base64_decode_roundtrip_values() {
        // "PNG" 與含 padding/空白的已知值
        assert_eq!(decode_base64("UE5H").unwrap(), b"PNG");
        assert_eq!(decode_base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode_base64("aGVs\nbG8=").unwrap(), b"hello");
        assert_eq!(decode_base64("YQ==").unwrap(), b"a");
        assert!(decode_base64("!!!").is_err());
        assert!(decode_base64("Y").is_err());
    }

    #[test]
    fn screenshot_filename_sanitized() {
        assert_eq!(sanitize_filename("NVDA-30m.png"), "NVDA-30m.png");
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd.png");
        assert_eq!(sanitize_filename("..\\..\\evil.png"), "evil.png");
        assert_eq!(sanitize_filename("截圖 1.png"), "1.png");
        assert_eq!(sanitize_filename(""), "screenshot.png");
        assert_eq!(sanitize_filename("..."), "screenshot.png");
        assert_eq!(sanitize_filename("chart"), "chart.png");
    }

    #[test]
    fn screenshot_forced_png_and_reserved_names() {
        assert_eq!(sanitize_filename("chart.jpg"), "chart.png", "強制 .png");
        assert_eq!(sanitize_filename("chart.PNG"), "chart.png");
        assert_eq!(sanitize_filename("chart.tar.gz"), "chart.tar.png");
        assert_eq!(sanitize_filename("CON.png"), "CON-screenshot.png");
        assert_eq!(sanitize_filename("con"), "con-screenshot.png");
        assert_eq!(sanitize_filename("COM1.png"), "COM1-screenshot.png");
        assert_eq!(sanitize_filename("LPT9"), "LPT9-screenshot.png");
        assert_eq!(
            sanitize_filename("COM10.png"),
            "COM10.png",
            "COM10 非保留名"
        );
        assert_eq!(sanitize_filename("NVDA-30m.png"), "NVDA-30m.png");
    }

    #[test]
    fn screenshot_png_magic_and_no_silent_overwrite() {
        let png: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
        assert!(validate_png(&png).is_ok());
        assert!(validate_png(b"not a png at all").is_err());
        assert!(validate_png(&[]).is_err());
        assert!(validate_png(&vec![0x89u8; super::MAX_SCREENSHOT_BYTES + 1]).is_err());
        let dir = std::env::temp_dir().join(format!("rustview-shot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = write_screenshot(&dir, "chart.png", &png).unwrap();
        let second = write_screenshot(&dir, "chart.png", &png).unwrap();
        assert_ne!(first, second, "同名不靜默覆蓋");
        assert!(second.to_string_lossy().ends_with("chart-1.png"));
        assert_eq!(std::fs::read(&first).unwrap(), png, "原檔未被覆蓋");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn command_param_limits() {
        assert!(validate_settings(&IndicatorSettings::default()).is_ok());
        let bad = IndicatorSettings {
            ma_periods: vec![0],
            ..Default::default()
        };
        assert!(validate_settings(&bad).is_err());
        let bad = IndicatorSettings {
            ma_periods: vec![5; 21],
            ..Default::default()
        };
        assert!(validate_settings(&bad).is_err());
        let bad = IndicatorSettings {
            envelope_pct: f64::NAN,
            ..Default::default()
        };
        assert!(validate_settings(&bad).is_err());
        let candle = Candle {
            time: 1,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: None,
        };
        assert!(validate_candles(&[candle], 10, "K 線").is_ok());
        assert!(validate_candles(&vec![candle; 11], 10, "K 線").is_err());
        let mut bad_candle = candle;
        bad_candle.volume = Some(-1.0);
        assert!(validate_candles(&[bad_candle], 10, "K 線").is_err());
    }
}
