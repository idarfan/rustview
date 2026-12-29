//! Finnhub 即時報價（選用；使用者自備金鑰）。
//!
//! API 核對（2026-12-29，官方 swagger.json 與文件）：
//! - Base URL：https://finnhub.io/api/v1，金鑰放 `X-Finnhub-Token` 標頭（不進網址，避免外洩到錯誤訊息）
//! - `/quote`：美股即時報價，未標示付費；`/stock/candle`、`/stock/bidask` 為付費，故不使用
//! - 超量回 429，另有每秒 30 次上限；免費方案每分鐘額度文件未明載。金鑰常與其他程式共用，
//!   故自限每分鐘 30 次，並以快取＋輪流更新撐住整份清單
//! - 盤前盤後 `c` 仍是正規盤收盤價，不會變動（2026-12-29 盤前實測），收盤後抓一次即可
//! - 查無代號回 200 且各欄為 0
use crate::eastern;
use crate::models::Quote;
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const BASE: &str = "https://finnhub.io/api/v1";
const MAX_PER_MINUTE: usize = 30;
/// 單輪上限：前端每 30 秒刷新一輪，兩輪合計不超過每分鐘額度
const MAX_PER_BATCH: usize = 15;
const COOLDOWN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq)]
pub enum FetchError {
    /// 401／403：金鑰無效或無權限
    Auth,
    /// 429：超過額度
    RateLimited,
    Other(String),
}

/// 滑動視窗限流；429 後整體冷卻。
#[derive(Default)]
pub(crate) struct Limiter {
    calls: VecDeque<Instant>,
    blocked_until: Option<Instant>,
}

impl Limiter {
    /// 申請 want 次額度，回實際可用次數
    pub(crate) fn take(&mut self, want: usize, now: Instant) -> usize {
        if self.blocked_until.is_some_and(|t| now < t) {
            return 0;
        }
        while let Some(t) = self.calls.front() {
            if now.duration_since(*t) < Duration::from_secs(60) {
                break;
            }
            self.calls.pop_front();
        }
        let n = want.min(MAX_PER_MINUTE - self.calls.len());
        self.calls.extend(std::iter::repeat_n(now, n));
        n
    }
    pub(crate) fn block(&mut self, now: Instant) {
        self.blocked_until = Some(now + COOLDOWN);
    }
}

/// 限流狀態與每檔最近一次結果（None = Finnhub 查無此檔）
#[derive(Default)]
pub(crate) struct Live {
    pub(crate) limiter: Limiter,
    cache: HashMap<String, (Option<LiveQuote>, i64)>,
}

static LIVE: LazyLock<Mutex<Live>> = LazyLock::new(Mutex::default);

/// 最近一次正規盤收盤的時間
fn last_regular_close(now: i64) -> Option<i64> {
    let today = eastern::to_eastern(now).days;
    (0..10).find_map(|back| {
        let day = today - back;
        let close = eastern::eastern_to_unix(day, eastern::regular_session_close_secs(day)?);
        (close <= now).then_some(close)
    })
}

/// 休市期間價格不變：收盤（留 5 分鐘讓收盤價定案）之後抓過就不必再抓
fn needs_fetch(fetched_at: Option<i64>, now: i64) -> bool {
    let Some(at) = fetched_at else { return true };
    crate::yahoo::is_regular_session(now)
        || last_regular_close(now).is_none_or(|close| at < close + 300)
}

/// Yahoo 代號 → Finnhub 代號；指數不支援回 None。類股 BRK-B → BRK.B。
pub fn to_finnhub_symbol(symbol: &str) -> Option<String> {
    (!symbol.starts_with('^')).then(|| symbol.replace('-', "."))
}

pub fn validate_key(key: &str) -> Result<()> {
    if (10..=64).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(());
    }
    Err(anyhow!(
        "金鑰格式不正確：應為英數字組成的一串文字，沒有空白或引號"
    ))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveQuote {
    pub price: f64,
    pub prev_close: Option<f64>,
    pub day_high: Option<f64>,
    pub day_low: Option<f64>,
    pub time: Option<i64>,
}

/// 0 代表沒有資料，不是價格
pub fn parse_quote(v: &Value) -> Option<LiveQuote> {
    let num = |k: &str| v.get(k).and_then(Value::as_f64).filter(|x| *x > 0.0);
    Some(LiveQuote {
        price: num("c")?,
        prev_close: num("pc"),
        day_high: num("h"),
        day_low: num("l"),
        time: v.get("t").and_then(Value::as_i64).filter(|t| *t > 0),
    })
}

/// 即時價可比 Yahoo 早多少秒仍採用：盤中只容許輪流更新的一輪（60 秒）；
/// 收盤後兩邊記錄同一筆收盤價的時間會差幾十秒到數分鐘
fn allowed_lag(yahoo_time: i64) -> i64 {
    if crate::yahoo::is_regular_session(yahoo_time) {
        60
    } else {
        300
    }
}

/// 把即時價套到 Yahoo 報價上；即時價明顯比 Yahoo 舊時不套用。名稱、成交量、延長時段價仍取自 Yahoo。
pub fn apply(quote: &mut Quote, live: &LiveQuote) {
    if let (Some(a), Some(b)) = (live.time, quote.market_time) {
        if a + allowed_lag(b) < b {
            return;
        }
    }
    quote.price = Some(live.price);
    quote.prev_close = live.prev_close.or(quote.prev_close);
    quote.change = quote.prev_close.map(|p| live.price - p);
    quote.change_pct = quote
        .prev_close
        .filter(|p| *p != 0.0)
        .map(|p| (live.price / p - 1.0) * 100.0);
    quote.day_high = live.day_high.or(quote.day_high);
    quote.day_low = live.day_low.or(quote.day_low);
    quote.market_time = live.time.max(quote.market_time);
    quote.realtime = true;
    quote.error = None;
}

fn fetch_one(base: &str, key: &str, symbol: &str) -> std::result::Result<Value, FetchError> {
    let other = |e: String| FetchError::Other(e);
    let resp = crate::yahoo::client()
        .map_err(|e| other(e.to_string()))?
        .get(format!(
            "{base}/quote?symbol={}",
            crate::yahoo::encode_public(symbol)
        ))
        .header("X-Finnhub-Token", key)
        .timeout(Duration::from_secs(6))
        .send()
        .map_err(|e| other(format!("網路失敗：{e}")))?;
    match resp.status().as_u16() {
        200 => {}
        401 | 403 => return Err(FetchError::Auth),
        429 => return Err(FetchError::RateLimited),
        s => return Err(other(format!("HTTP {s}"))),
    }
    let text = resp.text().map_err(|e| other(e.to_string()))?;
    serde_json::from_str(&text).map_err(|_| other("回應格式不正確".into()))
}

/// 儲存前驗證金鑰是否可用
pub fn check_key(key: &str) -> Result<()> {
    check_key_at(BASE, key)
}
pub(crate) fn check_key_at(base: &str, key: &str) -> Result<()> {
    validate_key(key)?;
    match fetch_one(base, key, "AAPL") {
        // 429 代表金鑰有效，只是目前超量
        Ok(_) | Err(FetchError::RateLimited) => Ok(()),
        Err(FetchError::Auth) => Err(anyhow!("Finnhub 不接受這把金鑰，請確認是否複製完整")),
        Err(FetchError::Other(e)) => Err(anyhow!("無法連線 Finnhub 驗證金鑰：{e}")),
    }
}

/// 取一批即時價。回（與輸入等長的結果, 要告知使用者的問題）。
/// 額度不夠時先更新第一檔（目前圖表）與最久沒更新的，其餘用上次結果；
/// 上次結果是否已過時由 `apply` 與 Yahoo 的時間比較決定。
pub fn fetch_live(key: &str, symbols: &[String]) -> (Vec<Option<LiveQuote>>, Option<String>) {
    fetch_live_at(BASE, key, symbols, &LIVE, crate::yahoo::now_unix())
}
pub(crate) fn fetch_live_at(
    base: &str,
    key: &str,
    symbols: &[String],
    live: &Mutex<Live>,
    now: i64,
) -> (Vec<Option<LiveQuote>>, Option<String>) {
    let lock = || live.lock().unwrap_or_else(|e| e.into_inner());
    let jobs: Vec<(String, String)> = {
        let mut state = lock();
        let mut jobs: Vec<(usize, i64, &String, String)> = symbols
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let at = state.cache.get(s).map(|(_, at)| *at);
                needs_fetch(at, now).then_some((i, at.unwrap_or(0), s, to_finnhub_symbol(s)?))
            })
            .collect();
        jobs.sort_by_key(|(i, at, ..)| (*i != 0, *at, *i));
        let want = jobs.len().min(MAX_PER_BATCH);
        let granted = state.limiter.take(want, Instant::now());
        jobs.into_iter()
            .take(granted)
            .map(|(_, _, s, f)| (s.clone(), f))
            .collect()
    };
    let mut notice = None;
    for batch in jobs.chunks(8) {
        let results: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|(s, f)| (s, scope.spawn(move || fetch_one(base, key, f))))
                .collect();
            handles
                .into_iter()
                .map(|(s, h)| {
                    let failed = Err(FetchError::Other("執行緒失敗".into()));
                    (s, h.join().unwrap_or(failed))
                })
                .collect()
        });
        for (s, r) in results {
            match r {
                Ok(v) => {
                    lock().cache.insert(s.clone(), (parse_quote(&v), now));
                }
                Err(FetchError::Auth) => {
                    let msg = "Finnhub 金鑰已失效，報價改用 Yahoo；請重新設定";
                    return (vec![None; symbols.len()], Some(msg.to_string()));
                }
                Err(FetchError::RateLimited) => {
                    lock().limiter.block(Instant::now());
                    notice = Some("Finnhub 額度暫時用完（可能有其他程式共用金鑰），稍後自動恢復");
                }
                Err(FetchError::Other(_)) => {} // 個別失敗沿用上次結果或 Yahoo
            }
        }
        if notice.is_some() {
            break;
        }
    }
    let state = lock();
    let out = symbols
        .iter()
        .map(|s| state.cache.get(s).and_then(|(q, _)| *q))
        .collect();
    (out, notice.map(String::from))
}

/// Watchlist 報價：Yahoo 整批為底，有金鑰時疊上 Finnhub 即時價；任一來源失效都還有另一個。
pub fn fetch_quotes(key: Option<&str>, symbols: &[String]) -> Result<(Vec<Quote>, Option<String>)> {
    let symbols: Vec<String> = symbols
        .iter()
        .map(|s| crate::yahoo::normalize_symbol(s))
        .collect();
    let symbols = symbols.as_slice();
    let Some(key) = key else {
        return Ok((crate::yahoo::fetch_quotes(symbols)?, None));
    };
    let (yahoo, (live, notice)) = std::thread::scope(|scope| {
        let live = scope.spawn(|| fetch_live(key, symbols));
        let yahoo = crate::yahoo::fetch_quotes(symbols);
        (yahoo, live.join().unwrap_or_default())
    });
    merge(symbols, yahoo, &live).map(|quotes| (quotes, notice))
}

pub(crate) fn merge(
    symbols: &[String],
    yahoo: Result<Vec<Quote>>,
    live: &[Option<LiveQuote>],
) -> Result<Vec<Quote>> {
    let mut quotes = match yahoo {
        Ok(q) => q,
        // Yahoo 整批失敗：Finnhub 有資料就先撐著
        Err(e) if live.iter().all(Option::is_none) => return Err(e),
        Err(_) => symbols
            .iter()
            .map(|s| crate::yahoo::missing_quote(s))
            .collect(),
    };
    for (q, l) in quotes.iter_mut().zip(live) {
        if let Some(l) = l {
            apply(q, l);
        }
    }
    Ok(quotes)
}
