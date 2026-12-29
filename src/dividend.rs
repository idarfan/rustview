//! 除息資訊：Yahoo chart API events=div（歷史除息紀錄）。
//! 只有歷史、無未來公告日與發放日：下次除息以歷史 cadence 推估並標示預估，
//! 發放日回 None 前端寫「未填寫」。無配息與抓取失敗嚴格分開。
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DividendInfo {
    pub symbol: String,
    pub has_dividend: bool,
    pub last_date: Option<i64>,
    pub last_amount: Option<f64>,
    /// 月配/季配/半年配/年配/不定期/未知（歷史間隔推定）
    pub frequency: String,
    pub trailing_12m: f64,
    /// 近12月合計/現價（抓取當下價）；前端以即時價重算顯示
    pub yield_pct: Option<f64>,
    pub next_estimated_date: Option<i64>,
    pub payment_date: Option<i64>,
    pub history_count: usize,
    pub currency: String,
    /// 可能已停配（最後除息距今遠超歷史間隔）：此時不推估下次日期
    #[serde(default)]
    pub possibly_discontinued: bool,
    /// 附註（停配疑慮/不定期不推估/未來紀錄忽略/快取寫入失敗等），前端明示
    #[serde(default)]
    pub note: Option<String>,
}

/// 解析 events.dividends：{"<ts>": {"amount": x, "date": ts}, ...}
/// 回傳依日期升冪的 (date, amount)。
pub fn parse_dividends(value: &Value) -> Vec<(i64, f64)> {
    let mut out = Vec::new();
    if let Some(map) = value
        .pointer("/chart/result/0/events/dividends")
        .and_then(|v| v.as_object())
    {
        for item in map.values() {
            if let (Some(date), Some(amount)) = (
                item.get("date").and_then(|v| v.as_i64()),
                item.get("amount").and_then(|v| v.as_f64()),
            ) {
                if amount > 0.0 {
                    out.push((date, amount));
                }
            }
        }
    }
    out.sort_by_key(|(d, _)| *d);
    // 同日多筆（特別股利+定期股利）合併合計保留，不可 dedup 丟棄一筆
    let mut merged: Vec<(i64, f64)> = Vec::with_capacity(out.len());
    for (d, a) in out {
        match merged.last_mut() {
            Some((ld, la)) if *ld == d => *la += a,
            _ => merged.push((d, a)),
        }
    }
    merged
}

fn median_gap_days(history: &[(i64, f64)]) -> Option<f64> {
    if history.len() < 2 {
        return None;
    }
    let mut gaps: Vec<f64> = history
        .windows(2)
        .rev()
        .take(8)
        .map(|w| (w[1].0 - w[0].0) as f64 / 86_400.0)
        .filter(|g| *g > 0.0)
        .collect();
    if gaps.is_empty() {
        return None;
    }
    gaps.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some(gaps[gaps.len() / 2])
}

pub fn frequency_label(median_gap: Option<f64>) -> &'static str {
    match median_gap {
        None => "未知（紀錄不足）",
        Some(g) if (20.0..=45.0).contains(&g) => "月配",
        Some(g) if (70.0..=115.0).contains(&g) => "季配",
        Some(g) if (150.0..=215.0).contains(&g) => "半年配",
        Some(g) if (320.0..=410.0).contains(&g) => "年配",
        Some(_) => "不定期",
    }
}

/// 由歷史紀錄組裝除息卡（純函數可測）。price 為現價（算殖利率，可 None）。
/// 未來日期紀錄不當最近除息（排除並附註）；不定期/紀錄不足不推估下次；
/// 最後除息距今超過歷史間隔門檻（gap*1.8+30 天）視為可能停配，不推估。
pub fn build_dividend_info(
    symbol: &str,
    history: &[(i64, f64)],
    price: Option<f64>,
    now: i64,
    currency: &str,
) -> DividendInfo {
    let future_count = history.iter().filter(|(d, _)| *d > now).count();
    let past: Vec<(i64, f64)> = history.iter().copied().filter(|(d, _)| *d <= now).collect();
    let trailing_12m: f64 = past
        .iter()
        .filter(|(d, _)| *d > now - 365 * 86_400)
        .map(|(_, a)| a)
        .sum();
    let gap = median_gap_days(&past);
    let frequency = frequency_label(gap);
    let regular = matches!(frequency, "月配" | "季配" | "半年配" | "年配");
    let mut notes: Vec<String> = Vec::new();
    if future_count > 0 {
        notes.push(format!(
            "來源含 {future_count} 筆未來日期紀錄，已忽略（不作最近除息）"
        ));
    }
    let (next_estimated_date, possibly_discontinued) = match (past.last(), gap) {
        (Some((last, _)), Some(g)) if regular && g >= 20.0 => {
            let since_last_days = (now - last) as f64 / 86_400.0;
            if since_last_days > g * 1.8 + 30.0 {
                notes.push(format!(
                    "最後除息距今 {since_last_days:.0} 天，遠超歷史間隔 {g:.0} 天，可能已停配，不推估下次除息"
                ));
                (None, true)
            } else {
                let mut next = *last as f64 + g * 86_400.0;
                while next <= now as f64 {
                    next += g * 86_400.0;
                }
                (Some(next as i64), false)
            }
        }
        (Some(_), Some(_)) if !regular => {
            notes.push("配息間隔不定期，不推估下次除息".to_string());
            (None, false)
        }
        (Some(_), None) => {
            notes.push("除息紀錄不足（少於 2 筆），無法推定頻率與下次日期".to_string());
            (None, false)
        }
        _ => (None, false),
    };
    DividendInfo {
        symbol: symbol.to_string(),
        has_dividend: !past.is_empty(),
        last_date: past.last().map(|(d, _)| *d),
        last_amount: past.last().map(|(_, a)| *a),
        frequency: frequency.to_string(),
        trailing_12m,
        yield_pct: match price {
            Some(p) if p > 0.0 && trailing_12m > 0.0 => Some(trailing_12m / p * 100.0),
            _ => None,
        },
        next_estimated_date,
        payment_date: None, // 來源無發放日，前端寫未填寫
        history_count: past.len(),
        currency: currency.to_string(),
        possibly_discontinued,
        note: if notes.is_empty() {
            None
        } else {
            Some(notes.join("；"))
        },
    }
}

/// 解析 Yahoo chart 回應為除息歷史（純函數可測）。
/// HTTP 200 但 chart.result 為 null 或 chart.error 非空 = 來源錯誤，
/// 回 Err 明示，不可誤報為無配息；result 存在但無 events 才是真無配息。
/// (除息歷史, 現價, 幣別)
pub type DividendResponse = (Vec<(i64, f64)>, Option<f64>, String);

pub fn parse_dividend_response(value: &Value) -> Result<DividendResponse> {
    if let Some(err) = value.pointer("/chart/error").filter(|e| !e.is_null()) {
        let desc = err
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("未知錯誤");
        let code = err.get("code").and_then(|v| v.as_str()).unwrap_or("");
        return Err(anyhow!("除息資料來源錯誤（{code}）：{desc}"));
    }
    let result = value
        .pointer("/chart/result/0")
        .filter(|r| !r.is_null())
        .ok_or_else(|| anyhow!("除息資料來源未回傳結果（result 為空），無法判定是否配息"))?;
    let meta = result.get("meta");
    let price = meta
        .and_then(|m| m.get("regularMarketPrice"))
        .and_then(|v| v.as_f64());
    let currency = meta
        .and_then(|m| m.get("currency"))
        .and_then(|v| v.as_str())
        .unwrap_or("") // 來源無幣別不假造 USD，前端顯示未填寫
        .to_string();
    Ok((parse_dividends(value), price, currency))
}

pub fn fetch_dividend(symbol: &str) -> Result<DividendInfo> {
    let symbol = crate::yahoo::normalize_symbol(symbol);
    let value = crate::yahoo::get_json_public(&format!(
        "https://query1.finance.yahoo.com/v8/finance/chart/{}?range=5y&interval=1d&events=div",
        crate::yahoo::encode_public(&symbol)
    ))
    .map_err(|e| anyhow!("除息資料抓取失敗（{symbol}）：{e:#}"))?;
    // 年配需多年紀錄推間隔：range=5y（2y 只有約 2 筆年配，間隔不可靠）
    let (history, price, currency) = parse_dividend_response(&value)
        .map_err(|e| anyhow!("除息資料抓取失敗（{symbol}）：{e:#}"))?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Ok(build_dividend_info(
        &symbol, &history, price, now, &currency,
    ))
}
