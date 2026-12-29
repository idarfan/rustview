//! Yahoo Finance 免費延遲資料。探測結果見 DESIGN.md。
use crate::models::{sum_volume, Candle, ChartData, Quote, SearchHit, SymbolMeta};
use anyhow::{anyhow, Context, Result};
use serde_json::Value;
use std::sync::OnceLock;
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36";

/// 指數別名 → Yahoo 符號（裸 VIX 實測 404，^VIX 可用）
pub fn normalize_symbol(input: &str) -> String {
    let s = input.trim().to_uppercase();
    match s.as_str() {
        "VIX" => "^VIX".into(),
        "SPX" => "^GSPC".into(),
        "DJI" => "^DJI".into(),
        "NDX" => "^NDX".into(),
        "RUT" => "^RUT".into(),
        "TNX" => "^TNX".into(),
        // 類股：TradingView 寫 BRK.B，Yahoo 要 BRK-B
        _ => match s.rsplit_once('.') {
            Some((base, class @ ("A" | "B" | "C"))) if !base.is_empty() => {
                format!("{base}-{class}")
            }
            _ => s,
        },
    }
}

/// 週期 → (Yahoo interval, range)。range 依探測：30m 超過 60 天回 422。
pub fn interval_range(interval: &str) -> Option<(&'static str, &'static str)> {
    Some(match interval {
        "1m" => ("1m", "5d"),
        "5m" => ("5m", "1mo"),
        "15m" => ("15m", "1mo"),
        "30m" => ("30m", "58d"), // 1M 區間之前要留 Env 100 等長週期指標的暖身資料
        "60m" | "1h" => ("60m", "1y"),
        "4h" => ("60m", "1y"), // 抓 60m 後 Rust 聚合
        "1d" => ("1d", "5y"),
        "1wk" => ("1wk", "10y"),
        "1mo" => ("1mo", "max"),
        _ => return None,
    })
}

/// 全程共用一個 client：重用連線，不必每次請求都重載系統憑證與重做 TLS 交握。
pub(crate) fn client() -> Result<&'static reqwest::blocking::Client> {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c);
    }
    let built = reqwest::blocking::Client::builder()
        .user_agent(UA)
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(15))
        // 閒置連線早於伺服器關閉前先丟，免得 30 秒後刷新撞到已斷的連線
        .pool_idle_timeout(Duration::from_secs(15))
        .build()
        .context("建立 HTTP client 失敗")?;
    Ok(CLIENT.get_or_init(|| built))
}

pub(crate) fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// chart API 網址。range=max 不可直接用：Yahoo 會把月線自動降成季線
/// （2026-12-29 實測 dataGranularity 變 3mo），改以 period1/period2 指定全期。
pub(crate) fn chart_url(
    symbol: &str,
    interval: &str,
    range: &str,
    pre_post: bool,
    now: i64,
) -> String {
    let span = if range == "max" {
        format!("period1=0&period2={now}")
    } else {
        format!("range={range}")
    };
    format!(
        "https://query1.finance.yahoo.com/v8/finance/chart/{}?{span}&interval={interval}&includePrePost={pre_post}",
        encode(symbol)
    )
}

fn interval_secs(interval: &str) -> Option<i64> {
    Some(match interval {
        "1m" => 60,
        "5m" => 300,
        "15m" => 900,
        "30m" => 1800,
        "60m" => 3600,
        _ => return None,
    })
}

/// 清掉 Yahoo 附在序列尾端的「即時報價根」，否則最後一期會多出一根假 K 線：
/// - 最後一根與前一根屬同一期（如月線尾端的當日報價）→ 併入前一根。
/// - 正規盤收盤時刻那根零量、四價相同的根 → 移除（不是真的 K 線）。
pub fn fold_live_quote(candles: &mut Vec<Candle>, y_interval: &str, pre_post: bool) {
    use crate::eastern::{regular_session_close_secs, to_eastern, week_start_days};
    let [.., prev, last] = candles.as_slice() else {
        return;
    };
    let (prev, last) = (*prev, *last);
    let (a, b) = (to_eastern(prev.time), to_eastern(last.time));
    let same_period = match y_interval {
        "1d" => a.days == b.days,
        "1wk" => week_start_days(a.days) == week_start_days(b.days),
        "1mo" => (a.year, a.month) == (b.year, b.month),
        other => interval_secs(other).is_some_and(|s| last.time - prev.time < s),
    };
    if same_period {
        candles.pop();
        if let Some(bar) = candles.last_mut() {
            // 指數的報價根會帶 0（如 ^VIX open=0），0 不是價格，不併入
            for v in [last.open, last.high, last.low, last.close] {
                if v > 0.0 {
                    bar.high = bar.high.max(v);
                    bar.low = bar.low.min(v);
                }
            }
            if last.close > 0.0 {
                bar.close = last.close;
            }
            // 週/月根不含當日量，須相加；日線那根本身就是當日量，取大者
            bar.volume = if y_interval == "1d" {
                match (bar.volume, last.volume) {
                    (Some(x), Some(y)) => Some(x.max(y)),
                    (x, y) => x.or(y),
                }
            } else {
                sum_volume(bar.volume, last.volume)
            };
        }
        return;
    }
    let flat = last.open == last.close && last.high == last.low && last.open == last.high;
    let after_close = regular_session_close_secs(b.days).is_none_or(|c| b.secs_of_day >= c);
    if interval_secs(y_interval).is_some()
        && !pre_post
        && flat
        && last.volume.unwrap_or(0.0) == 0.0
        && after_close
    {
        candles.pop();
    }
}

pub(crate) fn encode_public(s: &str) -> String {
    encode(s)
}
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b',' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub(crate) fn get_json_public(url: &str) -> Result<Value> {
    get_json(url)
}
fn get_json(url: &str) -> Result<Value> {
    // 斷線、逾時、限流與伺服器錯誤多為暫時性，稍候重試；其餘錯誤直接回報
    const RETRY_DELAYS_MS: [u64; 2] = [400, 1500];
    let mut delays = RETRY_DELAYS_MS.iter();
    loop {
        match get_json_once(url) {
            Ok(v) => return Ok(v),
            Err((e, transient)) => match delays.next() {
                Some(ms) if transient => std::thread::sleep(Duration::from_millis(*ms)),
                _ => return Err(e),
            },
        }
    }
}

/// 單次請求；錯誤附帶「是否為暫時性」。
fn get_json_once(url: &str) -> std::result::Result<Value, (anyhow::Error, bool)> {
    let client = client().map_err(|e| (e, false))?;
    let resp = client.get(url).send().map_err(|e| {
        let mut msg = format!("網路失敗：{e}");
        let mut src = std::error::Error::source(&e);
        while let Some(s) = src {
            msg.push_str(&format!(" / {s}"));
            src = s.source();
        }
        (anyhow!(msg), true)
    })?;
    let status = resp.status();
    let transient = status.as_u16() == 429 || status.is_server_error();
    let text = resp
        .text()
        .map_err(|e| (anyhow!("讀取回應失敗：{e}"), true))?;
    let value: Value = serde_json::from_str(&text).map_err(|_| {
        (
            anyhow!("資料來源回應非 JSON（HTTP {status}）"),
            transient || status.is_success(),
        )
    })?;
    if !status.is_success() {
        // Yahoo 錯誤格式：{"chart":{"error":{"code":..,"description":..}}}
        let desc = value
            .pointer("/chart/error/description")
            .or_else(|| value.pointer("/spark/error/description"))
            .or_else(|| value.pointer("/finance/error/description"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let err = if status.as_u16() == 404 {
            anyhow!("代號不存在或已下市（{desc}）")
        } else {
            anyhow!("資料來源錯誤 HTTP {status}：{desc}")
        };
        return Err((err, transient));
    }
    Ok(value)
}

fn f64_at(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| x.as_f64())
}
fn str_at(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

pub fn parse_meta(m: &Value) -> SymbolMeta {
    SymbolMeta {
        symbol: str_at(m, "symbol"),
        name: {
            let long = str_at(m, "longName");
            if long.is_empty() {
                str_at(m, "shortName")
            } else {
                long
            }
        },
        exchange: str_at(m, "exchangeName"),
        full_exchange: str_at(m, "fullExchangeName"),
        currency: str_at(m, "currency"),
        instrument_type: str_at(m, "instrumentType"),
        price: f64_at(m, "regularMarketPrice"),
        // 注意：只有 range=1d 時 chartPreviousClose 才是昨收，呼叫端負責
        prev_close: f64_at(m, "chartPreviousClose"),
        prev_close_error: None,
        day_high: f64_at(m, "regularMarketDayHigh"),
        day_low: f64_at(m, "regularMarketDayLow"),
        volume: f64_at(m, "regularMarketVolume"),
        week52_high: f64_at(m, "fiftyTwoWeekHigh"),
        week52_low: f64_at(m, "fiftyTwoWeekLow"),
        market_time: m.get("regularMarketTime").and_then(|x| x.as_i64()),
        gmtoffset: m
            .get("gmtoffset")
            .and_then(|x| x.as_i64())
            .unwrap_or(-18_000),
        timezone: str_at(m, "exchangeTimezoneName"),
    }
}

/// 解析 chart API 回應（純函數，可測）
pub fn parse_chart(value: &Value, interval: &str) -> Result<ChartData> {
    let result = value
        .pointer("/chart/result/0")
        .ok_or_else(|| anyhow!("資料不足：來源未回傳 K 線"))?;
    let meta = parse_meta(result.get("meta").unwrap_or(&Value::Null));
    let timestamps = result
        .get("timestamp")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow!("資料不足：無時間序列"))?;
    let quote = result
        .pointer("/indicators/quote/0")
        .ok_or_else(|| anyhow!("資料不足：無 OHLC"))?;
    let col = |key: &str| -> Vec<Option<f64>> {
        quote
            .get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().map(|x| x.as_f64()).collect())
            .unwrap_or_default()
    };
    let (opens, highs, lows, closes, volumes) = (
        col("open"),
        col("high"),
        col("low"),
        col("close"),
        col("volume"),
    );
    let mut candles = Vec::new();
    let mut dropped_null_candles = 0usize;
    for (i, ts) in timestamps.iter().enumerate() {
        let (Some(time), Some(o), Some(h), Some(l), Some(c)) = (
            ts.as_i64(),
            opens.get(i).cloned().flatten(),
            highs.get(i).cloned().flatten(),
            lows.get(i).cloned().flatten(),
            closes.get(i).cloned().flatten(),
        ) else {
            dropped_null_candles += 1; // null 列濾掉並計數明示（不靜默）
            continue;
        };
        candles.push(Candle {
            time,
            open: o,
            high: h,
            low: l,
            close: c,
            // volume null = 未知（None），不可當 0；負值/非有限同視為未知
            volume: volumes
                .get(i)
                .cloned()
                .flatten()
                .filter(|v| v.is_finite() && *v >= 0.0),
        });
    }
    if candles.is_empty() {
        return Err(anyhow!("資料不足：K 線為空"));
    }
    candles.sort_by_key(|c| c.time);
    let before_dedup = candles.len();
    candles.dedup_by_key(|c| c.time);
    dropped_null_candles += before_dedup - candles.len(); // 重複時間一併計數
    Ok(ChartData {
        meta,
        candles,
        interval: interval.to_string(),
        daily_candles: Vec::new(),
        daily_error: None,
        cleaned_clamped: 0,
        cleaned_dropped: 0,
        cleaned_unknown_volume: 0,
        cleaned_note: None,
        dropped_null_candles,
    })
}

/// 該根（bar 起始時間）是否在正規盤內：交易日 09:30–16:00 ET
/// （提早收盤日 09:30–13:00；週末/假日全日非正規盤）。
/// 假日/提早收盤以 NYSE 規則推算（見 eastern 行事曆），不寫死日期；
/// 特殊休市（國喪、天災、交易所公告）無法預知，為已知限制。
pub fn is_regular_session(unix: i64) -> bool {
    let et = crate::eastern::to_eastern(unix);
    match crate::eastern::regular_session_close_secs(et.days) {
        Some(close) => et.secs_of_day >= 9 * 3600 + 30 * 60 && et.secs_of_day < close,
        None => false,
    }
}

/// 清洗統計：夾回根數 / 丟棄根數 / 成交量未知保留根數
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanStats {
    pub clamped: usize,
    pub dropped: usize,
    pub unknown_volume: usize,
}

/// 清洗盤前盤後垃圾 indicative 根（v0.1.1，根因見 DESIGN）：
/// - 正規盤內根、盤外已知成交量 > 0 根：原樣保留，收盤可作後續基準。
/// - 盤外成交量未知（None/負值/NaN）：原樣保留、不夾不丟、單獨計數，
///   且不作基準（未知量不可當零量判定，也不可當有量信任）。
/// - 盤外零量根：與前一可信收盤偏離 >3% 整根丟棄；否則 high/low
///   夾回 open/close 範圍。零量根（夾回或丟棄）一律不更新基準，
///   垃圾值不污染後續判定。
/// - 無基準的第一根盤外零量根：自身振幅 (high-low)/min(open,close) >6%
///   視為垃圾整根丟棄；否則夾回保留但仍不作基準（價格真偽無從驗證）。
///
/// 回傳（清洗後序列, 統計）。
pub fn clean_extended_candles(candles: &[Candle]) -> (Vec<Candle>, CleanStats) {
    let mut out = Vec::with_capacity(candles.len());
    let mut stats = CleanStats::default();
    // 可信基準：僅正規盤根與盤外有量根的收盤
    let mut prev_close: Option<f64> = None;
    for c in candles {
        if is_regular_session(c.time) {
            if c.volume.is_none() {
                stats.unknown_volume += 1;
            }
            prev_close = Some(c.close);
            out.push(*c);
            continue;
        }
        match c.volume {
            Some(v) if v.is_finite() && v > 0.0 => {
                prev_close = Some(c.close);
                out.push(*c);
            }
            Some(0.0) => {
                // 盤外零量 indicative
                let garbage = match prev_close {
                    Some(prev) if prev > 0.0 => {
                        // 恰 3% 邊界保留（浮點誤差容忍 1e-9），超過才丟
                        (c.open / prev - 1.0).abs() > 0.03 + 1e-9
                            || (c.close / prev - 1.0).abs() > 0.03 + 1e-9
                    }
                    _ => {
                        // 無基準：以自身振幅判垃圾（零成交根振幅應近 0）
                        let base = c.open.min(c.close);
                        base > 0.0 && (c.high - c.low) / base > 0.06 + 1e-9
                    }
                };
                if garbage {
                    stats.dropped += 1;
                    continue; // 基準不更新
                }
                let mut fixed = *c;
                fixed.high = c.open.max(c.close);
                fixed.low = c.open.min(c.close);
                if fixed.high != c.high || fixed.low != c.low {
                    stats.clamped += 1;
                }
                out.push(fixed); // 零量根不作基準
            }
            _ => {
                // 成交量未知：保留原樣、單獨計數、不作基準
                stats.unknown_volume += 1;
                out.push(*c);
            }
        }
    }
    (out, stats)
}

pub fn fetch_chart(symbol: &str, interval: &str, pre_post: bool) -> Result<ChartData> {
    let symbol = normalize_symbol(symbol);
    let (y_interval, range) =
        interval_range(interval).ok_or_else(|| anyhow!("不支援的週期：{interval}"))?;
    let intraday = crate::bundle::is_intraday_interval(interval);
    let now = now_unix();
    let url = chart_url(&symbol, y_interval, range, pre_post, now);
    // 主圖、昨收、樞軸用日線互不相依，同時抓
    let (chart, quotes, daily) = std::thread::scope(|scope| {
        let quotes = scope.spawn(|| fetch_quotes(std::slice::from_ref(&symbol)));
        let daily = intraday.then(|| {
            scope.spawn(|| {
                let url = chart_url(&symbol, "1d", "1mo", false, now);
                let mut d = get_json(&url).and_then(|v| parse_chart(&v, "1d"))?;
                fold_live_quote(&mut d.candles, "1d", false);
                Ok::<_, anyhow::Error>(d.candles)
            })
        });
        let chart = get_json(&url);
        let quotes = quotes
            .join()
            .unwrap_or_else(|_| Err(anyhow!("報價執行緒失敗")));
        let daily = daily.map(|h| h.join().unwrap_or_else(|_| Err(anyhow!("日線執行緒失敗"))));
        (chart, quotes, daily)
    });
    let mut data = parse_chart(&chart?, interval)?;
    fold_live_quote(&mut data.candles, y_interval, pre_post);
    // chart 的 chartPreviousClose 非昨收，改用 spark range=1d 補昨收。
    // 失敗不擋主圖，但原因寫入 prev_close_error 明示（v0.1.4 不靜默）。
    match quotes {
        Ok(quotes) => match quotes.first() {
            Some(q) if q.error.is_none() && q.prev_close.is_some() => {
                data.meta.prev_close = q.prev_close;
                data.meta.prev_close_error = None;
                if data.meta.price.is_none() {
                    data.meta.price = q.price;
                }
            }
            Some(q) => {
                data.meta.prev_close = None;
                data.meta.prev_close_error = Some(match &q.error {
                    Some(e) => format!("昨收補抓失敗：spark 查無報價（{e}），漲跌對昨收未填寫"),
                    None => "昨收補抓失敗：spark 未回昨收，漲跌對昨收未填寫".to_string(),
                });
            }
            None => {
                data.meta.prev_close = None;
                data.meta.prev_close_error =
                    Some("昨收補抓失敗：spark 未回任何報價，漲跌對昨收未填寫".to_string());
            }
        },
        Err(e) => {
            data.meta.prev_close = None;
            data.meta.prev_close_error = Some(format!("昨收補抓失敗：{e:#}，漲跌對昨收未填寫"));
        }
    }
    // v0.1.1：盤前盤後零量 indicative 垃圾根清洗（指標以清洗後序列計算）
    if pre_post && intraday {
        let (cleaned, stats) = clean_extended_candles(&data.candles);
        data.candles = cleaned;
        data.cleaned_clamped = stats.clamped;
        data.cleaned_dropped = stats.dropped;
        data.cleaned_unknown_volume = stats.unknown_volume;
        data.cleaned_note = Some(if interval == "4h" {
            "清洗計數為 4h 聚合前 60m 根數；4h 僅聚合正規盤（週末/假日/提早收盤後/盤前盤後不入桶）"
                .to_string()
        } else {
            "清洗計數為盤前盤後零量 indicative 根；成交量未知根保留原樣另計".to_string()
        });
    }
    if interval == "4h" {
        // 美東當地時間逐根換算聚合（09:30/13:30 ET 錨定、正規盤 only、跨 DST 正確）
        data.candles = crate::indicators::aggregate_4h_eastern(&data.candles);
    }
    // 分鐘/小時面板的樞軸點以日線為基準；抓取失敗不擋主圖，原因記在 daily_error
    match daily {
        Some(Ok(candles)) => data.daily_candles = candles,
        Some(Err(e)) => data.daily_error = Some(format!("{e:#}")),
        None => {}
    }
    Ok(data)
}

/// 查無報價的列（介面明示，不丟列）
pub(crate) fn missing_quote(s: &str) -> Quote {
    Quote {
        symbol: s.to_string(),
        name: String::new(),
        price: None,
        prev_close: None,
        change: None,
        change_pct: None,
        volume: None,
        day_high: None,
        day_low: None,
        market_time: None,
        pre_price: None,
        post_price: None,
        extended_price: None,
        extended_price_time: None,
        extended_price_fetched_at: None,
        realtime: false,
        error: Some("查無報價".into()),
    }
}

/// 解析 spark 批次報價。壞代號在結果中消失 → 補一列 error 明示。
pub fn parse_spark(value: &Value, requested: &[String]) -> Vec<Quote> {
    let mut by_symbol: std::collections::HashMap<String, Quote> = Default::default();
    if let Some(results) = value.pointer("/spark/result").and_then(|v| v.as_array()) {
        for item in results {
            let symbol = str_at(item, "symbol");
            let meta = item.pointer("/response/0/meta");
            let Some(meta) = meta else { continue };
            let m = parse_meta(meta);
            let change = match (m.price, m.prev_close) {
                (Some(p), Some(prev)) => Some(p - prev),
                _ => None,
            };
            let change_pct = match (change, m.prev_close) {
                (Some(ch), Some(prev)) if prev != 0.0 => Some(ch / prev * 100.0),
                _ => None,
            };
            by_symbol.insert(
                symbol.clone(),
                Quote {
                    symbol,
                    name: m.name,
                    price: m.price,
                    prev_close: m.prev_close,
                    change,
                    change_pct,
                    volume: m.volume,
                    day_high: m.day_high,
                    day_low: m.day_low,
                    market_time: m.market_time,
                    // spark meta 實測無 preMarketPrice/postMarketPrice（2026-12-22 探測，
                    // NVDA/CSCO meta keys 皆無此二欄位）；若來源日後提供則自動帶入。
                    pre_price: f64_at(meta, "preMarketPrice"),
                    post_price: f64_at(meta, "postMarketPrice"),
                    // fulldayPrice 為涵蓋延長時段的最新價（實測與正規盤價不同），
                    // 無時間戳、無法區分盤前/盤後，前端標示須揭露。
                    extended_price: f64_at(meta, "fulldayPrice"),
                    extended_price_time: None, // 來源無成交時間戳，不假造
                    extended_price_fetched_at: None, // fetch_quotes 蓋抓取時間
                    realtime: false,
                    error: None,
                },
            );
        }
    }
    // requested 有重複代號時每筆都回報價（clone，不 remove）
    requested
        .iter()
        .map(|s| {
            by_symbol
                .get(s)
                .cloned()
                .unwrap_or_else(|| missing_quote(s))
        })
        .collect()
}

/// spark 一次最多 20 檔，超過整批回 HTTP 400（2026-12-29 實測）
const SPARK_MAX_SYMBOLS: usize = 20;

pub(crate) fn spark_urls(symbols: &[String]) -> Vec<(&[String], String)> {
    symbols
        .chunks(SPARK_MAX_SYMBOLS)
        .map(|chunk| {
            let url = format!(
                "https://query1.finance.yahoo.com/v7/finance/spark?symbols={}&range=1d&interval=1d",
                encode(&chunk.join(","))
            );
            (chunk, url)
        })
        .collect()
}

pub fn fetch_quotes(symbols: &[String]) -> Result<Vec<Quote>> {
    let normalized: Vec<String> = symbols.iter().map(|s| normalize_symbol(s)).collect();
    let mut out = Vec::new();
    for (chunk, url) in spark_urls(&normalized) {
        let value = get_json(&url)?;
        let fetched_at = now_unix();
        let mut quotes = parse_spark(&value, chunk);
        for q in &mut quotes {
            if q.extended_price.is_some() {
                q.extended_price_fetched_at = Some(fetched_at);
            }
        }
        out.extend(quotes);
    }
    Ok(out)
}

/// Yahoo search 美股交易所代碼（2026-12-22 實測：NMS/NYQ/NGM/PCX/BTS/PNK/CXI 等；
/// 另補 IEX 與常見別名代碼 NAS/NYS/AMX/ARCX/XNAS/XNYS/XASE/BATS）。
const US_EXCHANGES: &[&str] = &[
    "NMS", // NasdaqGS
    "NGM", // NasdaqGM
    "NCM", // NasdaqCM
    "NAS", // Nasdaq（別名代碼）
    "XNAS", "NYQ", // NYSE
    "NYS", // NYSE（別名代碼）
    "XNYS", "ASE", // NYSE American
    "AMX", // NYSE American（舊稱 AMEX 別名代碼）
    "XASE", "PCX",  // NYSE Arca
    "ARCX", // NYSE Arca（別名代碼）
    "BTS",  // Cboe BZX（BATS Trading）
    "BATS", "IEX", // IEX
    "CXI", // CBOE 指數
    "WCB", // Cboe（舊代碼）
    "PNK", // OTC Markets
    "OPR", // OPRA（選擇權報價來源，股票/ETF 偶有此標記）
];

/// 外國上市後綴（Yahoo 代號點後段）：.TO 多倫多、.DE XETRA、.L 倫敦、.HK 香港、
/// .T 東京、.SS/.SZ 上海/深圳等。類股別後綴（BRK.B、BF.B 的 .A/.B/.C）不在此列，保留。
const FOREIGN_SUFFIXES: &[&str] = &[
    "TO", "V", "NE", "CN", // 加拿大
    "DE", "F", "BE", "MU", "HM", "DU", "SG", // 德國
    "L", "IL", // 倫敦
    "PA", "AS", "BR", "LS", "MC", "MI", "SW", "VX", "VI", "WA", "PR", "ST", "OL", "CO", "HE", "IC",
    "AT", "IR", "TA", // 歐洲其他
    "HK", "T", "SS", "SZ", "TW", "TWO", "KS", "KQ", "SI", "KL", "JK", "BK", "NS", "BO", "AX",
    "NZ", // 亞太
    "SA", "MX", "BA", "SN", "JO", // 拉美/南非
];

fn has_foreign_suffix(symbol: &str) -> bool {
    match symbol.rsplit_once('.') {
        Some((_, suffix)) => FOREIGN_SUFFIXES.contains(&suffix.to_uppercase().as_str()),
        None => false,
    }
}

pub fn parse_search(value: &Value) -> Vec<SearchHit> {
    let mut hits = Vec::new();
    if let Some(quotes) = value.get("quotes").and_then(|v| v.as_array()) {
        for q in quotes {
            let symbol = str_at(q, "symbol");
            let exchange = str_at(q, "exchange");
            let quote_type = str_at(q, "quoteType");
            if symbol.is_empty() {
                continue;
            }
            // 指數一律放行（不論交易所，含 ^ 開頭）；股票/ETF 只留美股交易所，
            // 並濾掉外國上市後綴（保留 BRK.B 類股別後綴）。期貨/加密貨幣/選擇權濾掉。
            let keep = match quote_type.as_str() {
                "INDEX" => true,
                "EQUITY" | "ETF" => {
                    US_EXCHANGES.contains(&exchange.as_str()) && !has_foreign_suffix(&symbol)
                }
                _ => symbol.starts_with('^') && quote_type.is_empty(),
            };
            if !keep {
                continue;
            }
            hits.push(SearchHit {
                symbol,
                name: str_at(q, "shortname"),
                exchange,
                quote_type,
            });
        }
    }
    hits
}

pub fn search_symbols(query: &str) -> Result<Vec<SearchHit>> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    // 別名直接命中（如 VIX → ^VIX）
    let normalized = normalize_symbol(q);
    let url = format!(
        "https://query1.finance.yahoo.com/v1/finance/search?q={}&quotesCount=10&newsCount=0",
        encode(q)
    );
    let value = get_json(&url)?;
    let mut hits = parse_search(&value);
    if normalized != q.to_uppercase() && !hits.iter().any(|h| h.symbol == normalized) {
        hits.insert(
            0,
            SearchHit {
                symbol: normalized,
                name: q.to_uppercase(),
                exchange: String::new(),
                quote_type: "INDEX".into(),
            },
        );
    }
    Ok(hits)
}
