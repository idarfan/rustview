//! 公司 logo：TradingView symbol_search 查 logoid，再抓 s3-symbol-logo SVG。
//! 嚴格比對防貼錯：symbol 去除 <em> 後須與查詢代號完全相同，只接受美股
//! 交易所與 stock/fund/index/dr 類型；選不到或抓取失敗回 Err，前端 fallback
//! 首字母色塊。SVG 只作本機顯示、快取於 SQLite，不上傳。
use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

/// 美股交易所優先序（同名多筆時依此選；不在清單內的一律拒絕，
/// 例如 ANT 在 CSE 的 anteros-metals 不可選）。
const US_EXCHANGE_PRIORITY: &[&str] = &[
    "NASDAQ", "NYSE", "AMEX", "ARCA", "BATS", "CBOE", "IEX", "OTC",
];
const ALLOWED_TYPES: &[&str] = &["stock", "fund", "index", "dr"];

#[derive(Debug, Clone, PartialEq)]
pub struct LogoCandidate {
    pub symbol: String,
    pub exchange: String,
    pub kind: String,
    pub logoid: Option<String>,
}

/// 成功快取 TTL（30 天）：過期重抓，避免公司改名/換 logo 後永遠顯示舊圖
pub const LOGO_CACHE_TTL_SECS: i64 = 30 * 86_400;
/// 確定查無快取 TTL（1 小時）：只有來源明確回查無才負快取；
/// 網路/HTTP/格式等暫時錯誤不寫負快取，前端退避重試（v0.1.4）。
pub const LOGO_MISS_TTL_SECS: i64 = 3_600;
/// 單次 fetch_logos 代號上限
pub const LOGO_MAX_SYMBOLS: usize = 500;

#[derive(Debug, Clone, Serialize)]
pub struct LogoResult {
    pub symbol: String,
    pub logoid: Option<String>,
    /// data:image/svg+xml;base64,...；None 表示 fallback 首字母色塊
    pub data_uri: Option<String>,
    pub error: Option<String>,
    /// 非致命警告（快取寫入失敗、過期快取暫用等），前端應明示不可吞
    #[serde(default)]
    pub warning: Option<String>,
    /// true = 暫時失敗，前端 session 內退避重試；false = 成功或確定查無
    #[serde(default)]
    pub retryable: bool,
    /// true = 來源確定查無符合 logo（指數等），首字母為最終 fallback
    #[serde(default)]
    pub not_found: bool,
}

/// 錯誤是否為「確定查無」：只有 fetch_logoid 回 Ok(None) 的訊息才算；
/// 網路/HTTP/非 JSON/SVG 失敗皆暫時錯誤，不得負快取（v0.1.4）。
pub fn is_definitive_logo_miss(error: &str) -> bool {
    error.starts_with("查無公司 logo")
}

/// 去除搜尋高亮標籤 <em>...</em> 與其他標籤，trim 後大寫。
pub fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_uppercase()
}

/// 查詢代號轉 TradingView 搜尋用代號：去 ^（^VIX→VIX）、大寫。
pub fn tv_query_symbol(symbol: &str) -> String {
    symbol.trim().trim_start_matches('^').to_uppercase()
}

/// TradingView 搜尋變體（依序嘗試，候選 symbol 須與任一變體完全相同）：
/// - 指數別名：^GSPC→SPX（TV 指數代號 SPX）、^DJI→DJI、^NDX→NDX、
///   ^RUT→RUT、^VIX→VIX、^TNX→TNX，另保留去 ^ 原形。
/// - 類股別：BRK.B 保留點形（TV 為 NYSE:BRK.B），另試去點 BRKB 與
///   斜線 BRK/B；BRK-B（Yahoo 形）轉點形 BRK.B 再試其餘變體。
///
/// 一般代號只有自身一個變體。
/// 實測（2026-12-23）：BRK.B/BRK-B→berkshire-hathaway、BF.B→brown-forman
/// 命中；指數候選（SPX@SP、VIX@CBOE、DJI@DJ、NDX@NASDAQ）logoid 皆為
/// null，TradingView 不提供指數 logo，正確回查無走首字母 fallback，
/// 不可改選外國同名股（如 LSE 的 SPX）。
pub fn tv_query_variants(symbol: &str) -> Vec<String> {
    let raw = symbol.trim().to_uppercase();
    let base = tv_query_symbol(symbol);
    let mut out: Vec<String> = Vec::new();
    let mut push = |v: &str| {
        if !v.is_empty() && !out.iter().any(|x| x == v) {
            out.push(v.to_string());
        }
    };
    match base.as_str() {
        "GSPC" => {
            push("SPX");
            push("GSPC");
        }
        _ if raw.starts_with('^') => push(&base),
        _ if base.contains('.') || base.contains('-') => {
            let dotted = base.replace('-', ".");
            push(&dotted);
            push(&dotted.replace('.', ""));
            push(&dotted.replace('.', "/"));
            push(&base);
        }
        _ => push(&base),
    }
    out
}

fn valid_logoid(logoid: &str) -> bool {
    !logoid.is_empty()
        && logoid.len() <= 80
        && logoid
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// 解析 symbol_search 回應（{"symbols":[...]} 或直接陣列皆可，純函數可測）。
pub fn parse_symbol_search(value: &Value) -> Vec<LogoCandidate> {
    let arr = value
        .get("symbols")
        .and_then(|v| v.as_array())
        .or_else(|| value.as_array());
    let Some(arr) = arr else { return Vec::new() };
    arr.iter()
        .filter_map(|item| {
            let symbol = strip_tags(item.get("symbol")?.as_str()?);
            if symbol.is_empty() {
                return None;
            }
            Some(LogoCandidate {
                symbol,
                exchange: item
                    .get("exchange")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_uppercase(),
                kind: item
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_lowercase(),
                logoid: item
                    .get("logoid")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| valid_logoid(s)),
            })
        })
        .collect()
}

/// 主要上市交易所（實際上市地）：此層級內類型優先於交易所，
/// 避免同名 NASDAQ fund 蓋過 NYSE stock；次級交易所（BATS/CBOE/IEX/OTC）
/// 排在主要交易所之後，避免 OTC 同名 stock 蓋過主要交易所 fund。
const PRIMARY_EXCHANGES: &[&str] = &["NASDAQ", "NYSE", "AMEX", "ARCA"];

/// 從候選中選 logoid：symbol 與任一查詢變體完全相同 + 美股交易所 +
/// 允許類型 + logoid 有效。排序鍵：(交易所層級, 類型優先序, 交易所優先序)，
/// 類型 stock > fund > index > dr。選不到回 None。
pub fn select_logoid(query_symbol: &str, candidates: &[LogoCandidate]) -> Option<String> {
    let variants = tv_query_variants(query_symbol);
    candidates
        .iter()
        .filter(|c| variants.iter().any(|v| v == &c.symbol))
        .filter(|c| ALLOWED_TYPES.contains(&c.kind.as_str()))
        .filter_map(|c| {
            let ex = US_EXCHANGE_PRIORITY.iter().position(|e| *e == c.exchange)?;
            let tier = if PRIMARY_EXCHANGES.contains(&c.exchange.as_str()) {
                0
            } else {
                1
            };
            let ty = ALLOWED_TYPES.iter().position(|t| *t == c.kind)?;
            let logoid = c.logoid.clone()?;
            Some((tier, ty, ex, logoid))
        })
        .min_by_key(|(tier, ty, ex, _)| (*tier, *ty, *ex))
        .map(|(_, _, _, logoid)| logoid)
}

fn client() -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(UA)
        .timeout(Duration::from_secs(15))
        .build()
        .context("建立 HTTP client 失敗")
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 查 logoid（網路）：依變體逐一搜尋（BRK.B/^GSPC 等），任一命中即回。
/// 全部變體查無符合者回 Ok(None)；有變體網路/格式錯誤且無命中回 Err
/// （錯誤不可誤報為查無）。單變體代號只打一次。
pub fn fetch_logoid(symbol: &str) -> Result<Option<String>> {
    let mut first_err: Option<anyhow::Error> = None;
    for query in tv_query_variants(symbol) {
        match fetch_logoid_variant(symbol, &query) {
            Ok(Some(logoid)) => return Ok(Some(logoid)),
            Ok(None) => {}
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
    }
    match first_err {
        Some(e) => Err(e),
        None => Ok(None),
    }
}

fn fetch_logoid_variant(symbol: &str, query: &str) -> Result<Option<String>> {
    let query = query.to_string();
    let url = format!(
        "https://symbol-search.tradingview.com/symbol_search/?text={}&hl=1&exchange=&lang=en&type=&domain=production",
        encode(&query)
    );
    let resp = client()?
        .get(&url)
        .header("Origin", "https://www.tradingview.com")
        .header("Referer", "https://www.tradingview.com/")
        .send()
        .map_err(|e| anyhow!("logo 搜尋網路失敗：{e}"))?;
    let status = resp.status();
    let text = resp
        .text()
        .map_err(|e| anyhow!("logo 搜尋讀取回應失敗：{e}"))?;
    if !status.is_success() {
        return Err(anyhow!("logo 搜尋來源錯誤 HTTP {status}"));
    }
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| anyhow!("logo 搜尋回應非 JSON（HTTP {status}）"))?;
    Ok(select_logoid(symbol, &parse_symbol_search(&value)))
}

/// 抓 SVG 內容（網路），驗證確實是 SVG 且大小合理。
pub fn fetch_svg(logoid: &str) -> Result<String> {
    if !valid_logoid(logoid) {
        return Err(anyhow!("logoid 格式不合法：{logoid:?}"));
    }
    let url = format!("https://s3-symbol-logo.tradingview.com/{logoid}.svg");
    let resp = client()?
        .get(&url)
        .header("Referer", "https://www.tradingview.com/")
        .send()
        .map_err(|e| anyhow!("logo SVG 網路失敗：{e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(anyhow!("logo SVG 來源錯誤 HTTP {status}（{logoid}）"));
    }
    let text = resp
        .text()
        .map_err(|e| anyhow!("logo SVG 讀取回應失敗：{e}"))?;
    validate_svg(&text)?;
    Ok(text)
}

pub fn validate_svg(svg: &str) -> Result<()> {
    if svg.len() > 200_000 {
        return Err(anyhow!("logo SVG 過大（{} bytes），拒絕使用", svg.len()));
    }
    // TradingView SVG 開頭帶 <!-- by TradingView --> 註解，一併放行
    let head = svg.trim_start();
    if !(head.starts_with("<svg") || head.starts_with("<?xml") || head.starts_with("<!--"))
        || !svg.contains("<svg")
    {
        return Err(anyhow!(
            "logo 內容不是 SVG，拒絕使用（開頭：{:?}）",
            svg.chars().take(80).collect::<String>()
        ));
    }
    Ok(())
}

/// 手寫 base64 編碼（標準字母表含 padding），避免新增依賴。
pub fn encode_base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn svg_data_uri(svg: &str) -> String {
    format!(
        "data:image/svg+xml;base64,{}",
        encode_base64(svg.as_bytes())
    )
}

/// 快取決策（純函數可測）：成功快取 TTL 內且 SVG 格式有效才命中；
/// 過期回 Refetch 並帶舊圖（重抓失敗暫用）；格式異常視為未快取重抓；
/// 確定查無負快取 1 小時內回 MissFresh；暫時錯誤的舊負快取（v0.1.3
/// 以前寫入的 24 小時失敗快取）一律立即 Refetch，不再擋重試。
#[derive(Debug, Clone, PartialEq)]
pub enum LogoCacheDecision {
    Hit {
        logoid: Option<String>,
        svg: String,
    },
    MissFresh {
        logoid: Option<String>,
        error: Option<String>,
    },
    Refetch {
        stale: Option<(Option<String>, String)>,
        warning: Option<String>,
    },
}

pub fn decide_logo_cache(
    logoid: Option<&str>,
    svg: Option<&str>,
    fetched_at: i64,
    error: Option<&str>,
    now: i64,
) -> LogoCacheDecision {
    if let Some(svg) = svg {
        if validate_svg(svg).is_err() {
            return LogoCacheDecision::Refetch {
                stale: None,
                warning: Some("logo 快取內容格式異常，已重新抓取".to_string()),
            };
        }
        if now - fetched_at < LOGO_CACHE_TTL_SECS {
            return LogoCacheDecision::Hit {
                logoid: logoid.map(|s| s.to_string()),
                svg: svg.to_string(),
            };
        }
        return LogoCacheDecision::Refetch {
            stale: Some((logoid.map(|s| s.to_string()), svg.to_string())),
            warning: None,
        };
    }
    let definitive = error.is_some_and(is_definitive_logo_miss);
    if definitive && now - fetched_at < LOGO_MISS_TTL_SECS {
        return LogoCacheDecision::MissFresh {
            logoid: logoid.map(|s| s.to_string()),
            error: error.map(|s| s.to_string()),
        };
    }
    LogoCacheDecision::Refetch {
        stale: None,
        warning: None,
    }
}
