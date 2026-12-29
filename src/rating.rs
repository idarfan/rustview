//! TradingView 式技術評級（致敬版自算，非官方數值）與樞軸點。
//! 判定規則比照 TradingView「Technical Ratings」官方說明（2026-12-29 核對），逐條寫在 DESIGN.md。
use crate::bundle::is_intraday_interval;
use crate::eastern;
use crate::indicators::*;
use crate::models::{sum_volume, Candle};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vote {
    Buy,
    Neutral,
    Sell,
    /// 資料不足，排除計數
    Insufficient,
}

impl Vote {
    pub fn score(&self) -> Option<f64> {
        match self {
            Vote::Buy => Some(1.0),
            Vote::Neutral => Some(0.0),
            Vote::Sell => Some(-1.0),
            Vote::Insufficient => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatingRow {
    pub name: String,
    pub value: Option<f64>,
    pub vote: Vote,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Gauge {
    /// -1..1；無任何有效投票時為 None（前端顯示 null），label 為「資料不足」，不假裝中立
    pub score: Option<f64>,
    pub label: String,
    pub buy: usize,
    pub neutral: usize,
    pub sell: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PivotSet {
    pub name: String,
    /// None = TradingView 不顯示（DM 只有 P/R1/S1；負值支撐也不顯示）
    pub s3: Option<f64>,
    pub s2: Option<f64>,
    pub s1: Option<f64>,
    pub p: f64,
    pub r1: Option<f64>,
    pub r2: Option<f64>,
    pub r3: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TechnicalRating {
    pub oscillators: Gauge,
    pub moving_averages: Gauge,
    pub summary: Gauge,
    pub oscillator_rows: Vec<RatingRow>,
    pub ma_rows: Vec<RatingRow>,
    pub pivots: Vec<PivotSet>,
    /// 樞軸基準說明，如「樞軸基準：前一交易日 2026-12-19（美東）」；資料不足時說明原因
    pub pivot_note: String,
    /// 樞軸基準 K 線的時間（unix 秒）；資料不足為 None
    pub pivot_basis_time: Option<i64>,
    pub price: Option<f64>,
    pub data_time: Option<i64>,
}

pub fn label_for(score: f64) -> &'static str {
    if score < -0.5 {
        "強力賣出"
    } else if score < -0.1 {
        "賣出"
    } else if score <= 0.1 {
        "中立"
    } else if score <= 0.5 {
        "買入"
    } else {
        "強力買入"
    }
}

fn gauge_from(rows: &[RatingRow]) -> Gauge {
    let mut buy = 0;
    let mut neutral = 0;
    let mut sell = 0;
    let mut sum = 0.0;
    let mut n = 0;
    for r in rows {
        match r.vote {
            Vote::Buy => buy += 1,
            Vote::Neutral => neutral += 1,
            Vote::Sell => sell += 1,
            Vote::Insufficient => {}
        }
        if let Some(s) = r.vote.score() {
            sum += s;
            n += 1;
        }
    }
    let score = if n == 0 { None } else { Some(sum / n as f64) };
    Gauge {
        label: match score {
            Some(s) => label_for(s).to_string(),
            None => "資料不足".to_string(),
        },
        score,
        buy,
        neutral,
        sell,
    }
}

fn row(name: &str, value: Option<f64>, vote: Vote) -> RatingRow {
    let vote = if value.is_none() {
        Vote::Insufficient
    } else {
        vote
    };
    RatingRow {
        name: name.to_string(),
        value,
        vote,
    }
}

/// 需要前值/配對值（如 MACD Signal、Stochastic %D、上升/下降方向）才能判定的列：
/// 配對值缺失一律資料不足，不判中立。
fn row_paired(name: &str, value: Option<f64>, paired_present: bool, vote: Vote) -> RatingRow {
    if value.is_none() || !paired_present {
        return RatingRow {
            name: name.to_string(),
            value,
            vote: Vote::Insufficient,
        };
    }
    row(name, value, vote)
}

/// v0.1.4 短資料守衛：根數未達指標最少需求（週期+平滑+前值/配對）一律
/// 資料不足、value 留 None 不顯示假值、排除計數。EMA 首值種子使 MACD/
/// Bull Bear Power 任何根數都有值，舊版 3 根即可判強力買入，必須擋。
/// 最少根數逐指標推算（value 與前值/配對皆存在）：
/// RSI14=16、Stoch(14,3,3)=18、CCI20=21、ADX14=29（2*14+1）、AO=36、
/// Momentum10=12、MACD(12,26,9)=35（slow+signal）、StochRSI=31、
/// Williams14=15、Ultimate(7,14,28)=29；StochRSI 與 BBP 需 EMA50 判趨勢=50。
fn row_guarded(
    name: &str,
    min_bars: usize,
    actual_bars: usize,
    value: Option<f64>,
    paired_present: bool,
    vote: Vote,
) -> RatingRow {
    if actual_bars < min_bars {
        return RatingRow {
            name: name.to_string(),
            value: None,
            vote: Vote::Insufficient,
        };
    }
    row_paired(name, value, paired_present, vote)
}

/// 震盪指標判定（TradingView 公開規則）
fn oscillator_rows(candles: &[Candle]) -> Vec<RatingRow> {
    let n = candles.len();
    let cl = closes(candles);
    let mut rows = Vec::new();

    // RSI(14)：<30 且上升買入；>70 且下降賣出
    let r = rsi(&cl, 14);
    let (v, p) = (last_some(&r), prev_some(&r));
    rows.push(row_guarded(
        "RSI (14)",
        16,
        n,
        v,
        p.is_some(),
        match (v, p) {
            (Some(v), Some(p)) if v < 30.0 && v > p => Vote::Buy,
            (Some(v), Some(p)) if v > 70.0 && v < p => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    // 趨勢（StochRSI、BBP 用）：收盤相對 EMA50
    let last_close = cl.last().copied();
    let ema50 = last_some(&ema(&cl, 50));
    let uptrend = matches!((last_close, ema50), (Some(c), Some(e)) if c > e);
    let downtrend = matches!((last_close, ema50), (Some(c), Some(e)) if c < e);

    // Stochastic %K(14,3,3)：%K、%D 皆 <20 且 %K>%D 買入；皆 >80 且 %K<%D 賣出
    let st = stochastic(candles, 14, 3, 3);
    let (k, d) = (last_some(&st.k), last_some(&st.d));
    rows.push(row_guarded(
        "Stochastic %K (14, 3, 3)",
        18,
        n,
        k,
        d.is_some(),
        match (k, d) {
            (Some(k), Some(d)) if k < 20.0 && d < 20.0 && k > d => Vote::Buy,
            (Some(k), Some(d)) if k > 80.0 && d > 80.0 && k < d => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    // CCI(20)：<-100 且上升買入；>100 且下降賣出
    let c = cci(candles, 20);
    let (v, p) = (last_some(&c), prev_some(&c));
    rows.push(row_guarded(
        "CCI (20)",
        21,
        n,
        v,
        p.is_some(),
        match (v, p) {
            (Some(v), Some(p)) if v < -100.0 && v > p => Vote::Buy,
            (Some(v), Some(p)) if v > 100.0 && v < p => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    // ADX(14)：>20、+DI>-DI 且 ADX 上升買入；>20、+DI<-DI 且 ADX 下降賣出
    let a = adx(candles, 14);
    let (v, prev, pdi, mdi) = (
        last_some(&a.adx),
        prev_some(&a.adx),
        last_some(&a.plus_di),
        last_some(&a.minus_di),
    );
    rows.push(row_guarded(
        "ADX (14)",
        29,
        n,
        v,
        prev.is_some() && pdi.is_some() && mdi.is_some(),
        match (v, prev, pdi, mdi) {
            (Some(v), Some(b), Some(p), Some(m)) if v > 20.0 && p > m && v > b => Vote::Buy,
            (Some(v), Some(b), Some(p), Some(m)) if v > 20.0 && p < m && v < b => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    // Awesome Oscillator：穿越零軸，或同側連兩根後轉向（碟形，需前兩根）
    let ao = awesome_oscillator(candles);
    let v = last_some(&ao);
    let p = n.checked_sub(2).and_then(|i| ao[i]);
    let p2 = n.checked_sub(3).and_then(|i| ao[i]);
    rows.push(row_guarded(
        "Awesome Oscillator",
        36,
        n,
        v,
        p.is_some() && p2.is_some(),
        match (v, p, p2) {
            (Some(v), Some(p), _) if p <= 0.0 && v > 0.0 => Vote::Buy,
            (Some(v), Some(p), _) if p >= 0.0 && v < 0.0 => Vote::Sell,
            (Some(v), Some(p), Some(q)) if v > 0.0 && p > 0.0 && v > p && p < q => Vote::Buy,
            (Some(v), Some(p), Some(q)) if v < 0.0 && p < 0.0 && v < p && p > q => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    // Momentum(10)：上升買入，下降賣出
    let m = momentum(&cl, 10);
    let (v, p) = (last_some(&m), prev_some(&m));
    rows.push(row_guarded(
        "Momentum (10)",
        12,
        n,
        v,
        p.is_some(),
        match (v, p) {
            (Some(v), Some(p)) if v > p => Vote::Buy,
            (Some(v), Some(p)) if v < p => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    // MACD(12,26)：MACD > Signal 買入，反之賣出
    let mc = macd(&cl, 12, 26, 9);
    let (v, s) = (last_some(&mc.macd), last_some(&mc.signal));
    rows.push(row_guarded(
        "MACD (12, 26)",
        35,
        n,
        v,
        s.is_some(),
        match (v, s) {
            (Some(v), Some(s)) if v > s => Vote::Buy,
            (Some(v), Some(s)) if v < s => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    // Stochastic RSI Fast(3,3,14,14)：下跌趨勢中 K、D 皆 <20 且 K>D 買入；
    // 上升趨勢中 K、D 皆 >80 且 K<D 賣出
    let sr = stoch_rsi(&cl, 14, 14, 3, 3);
    let (k, d) = (last_some(&sr.k), last_some(&sr.d));
    rows.push(row_guarded(
        "Stochastic RSI Fast (3, 3, 14, 14)",
        50,
        n,
        k,
        d.is_some(),
        match (k, d) {
            (Some(k), Some(d)) if downtrend && k < 20.0 && d < 20.0 && k > d => Vote::Buy,
            (Some(k), Some(d)) if uptrend && k > 80.0 && d > 80.0 && k < d => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    // Williams %R(14)：<-80 且上升買入；>-20 且下降賣出
    let w = williams_r(candles, 14);
    let (v, p) = (last_some(&w), prev_some(&w));
    rows.push(row_guarded(
        "Williams %R (14)",
        15,
        n,
        v,
        p.is_some(),
        match (v, p) {
            (Some(v), Some(p)) if v < -80.0 && v > p => Vote::Buy,
            (Some(v), Some(p)) if v > -20.0 && v < p => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    // Bull Bear Power：上升趨勢且空方力道 <0 並回升買入；
    // 下跌趨勢且多方力道 >0 並減弱賣出
    let b = bull_bear_power(candles, 13);
    let e13 = ema(&cl, 13);
    let power = |back: usize| {
        let i = n.checked_sub(back)?;
        let e = e13[i]?;
        Some((candles[i].high - e, candles[i].low - e))
    };
    let (cur, prev) = (power(1), power(2));
    rows.push(row_guarded(
        "Bull Bear Power",
        50,
        n,
        last_some(&b),
        prev.is_some(),
        match (cur, prev) {
            (Some((_, bear)), Some((_, bear0))) if uptrend && bear < 0.0 && bear > bear0 => {
                Vote::Buy
            }
            (Some((bull, _)), Some((bull0, _))) if downtrend && bull > 0.0 && bull < bull0 => {
                Vote::Sell
            }
            _ => Vote::Neutral,
        },
    ));

    // Ultimate Oscillator(7,14,28)：>70 買入，<30 賣出
    let u = ultimate_oscillator(candles);
    let v = last_some(&u);
    rows.push(row_guarded(
        "Ultimate Oscillator (7, 14, 28)",
        29,
        n,
        v,
        true,
        match v {
            Some(v) if v > 70.0 => Vote::Buy,
            Some(v) if v < 30.0 => Vote::Sell,
            _ => Vote::Neutral,
        },
    ));

    rows
}

/// 移動平均判定：現價在均線之上買入、之下賣出
fn ma_rows(candles: &[Candle]) -> Vec<RatingRow> {
    let cl = closes(candles);
    let price = cl.last().cloned();
    let mut rows = Vec::new();
    // EMA 為 Pine 首值種子、任何根數都有值；均線列要求根數 >= period 才給值計票，
    // 不足一律資料不足（value 也留 None，不顯示假值）。
    let mut push = |name: String, period: usize, value: Option<f64>| {
        let value = if candles.len() >= period { value } else { None };
        let vote = match (price, value) {
            (Some(p), Some(v)) if p > v => Vote::Buy,
            (Some(p), Some(v)) if p < v => Vote::Sell,
            (Some(_), Some(_)) => Vote::Neutral,
            _ => Vote::Insufficient,
        };
        rows.push(row(&name, value, vote));
    };
    for period in [10usize, 20, 30, 50, 100, 200] {
        push(
            format!("EMA ({period})"),
            period,
            last_some(&ema(&cl, period)),
        );
    }
    for period in [10usize, 20, 30, 50, 100, 200] {
        push(
            format!("SMA ({period})"),
            period,
            last_some(&sma(&cl, period)),
        );
    }
    push("VWMA (20)".into(), 20, last_some(&vwma(candles, 20)));
    push("Hull MA (9)".into(), 9, last_some(&hull_ma(&cl, 9)));
    rows.insert(12, ichimoku_row(candles));
    rows
}

/// Ichimoku：依 TradingView 官方條件判定（不是單看現價與基準線）。
/// 買入：先行 A > 先行 B、基準線 > 先行 A、轉換線 > 基準線、現價 > 轉換線；
/// 賣出為全部反向。先行帶取顯示在當根的位置（26 根位移）。
fn ichimoku_row(candles: &[Candle]) -> RatingRow {
    const NAME: &str = "Ichimoku Base Line (9, 26, 52, 26)";
    const SHIFT: usize = 25;
    let n = candles.len();
    let conv = ichimoku_base(candles, 9);
    let base = ichimoku_base(candles, 26);
    let span_b = ichimoku_base(candles, 52);
    let value = last_some(&base);
    let lead = n.checked_sub(SHIFT + 1).and_then(|i| {
        let a = (conv[i]? + base[i]?) / 2.0;
        Some((a, span_b[i]?))
    });
    let vote = match (candles.last(), last_some(&conv), value, lead) {
        (Some(last), Some(c), Some(b), Some((la, lb))) => {
            if la > lb && b > la && c > b && last.close > c {
                Vote::Buy
            } else if la < lb && b < la && c < b && last.close < c {
                Vote::Sell
            } else {
                Vote::Neutral
            }
        }
        _ => Vote::Insufficient,
    };
    row(NAME, value, vote)
}

/// 樞軸點：`prev` 為前一週期高低收，`cur_open` 為本週期開盤（Woodie 用）。
/// 公式與空欄比照 TradingView 技術分析頁（以 AXP 實際頁面數值核對，見測試）。
pub fn pivot_points(prev: &Candle, cur_open: f64) -> Vec<PivotSet> {
    let (h, l, c, o) = (prev.high, prev.low, prev.close, prev.open);
    let range = h - l;
    // 價格不會是負數，TradingView 對負值支撐顯示「—」
    let make = |name: &str, p: f64, r: [Option<f64>; 3], s: [Option<f64>; 3]| {
        let pos = |v: Option<f64>| v.filter(|x| *x > 0.0);
        PivotSet {
            name: name.into(),
            p,
            r1: pos(r[0]),
            r2: pos(r[1]),
            r3: pos(r[2]),
            s1: pos(s[0]),
            s2: pos(s[1]),
            s3: pos(s[2]),
        }
    };
    let p = (h + l + c) / 3.0;
    let around = |mid: f64, steps: [f64; 3]| {
        (
            steps.map(|k| Some(mid + k * range)),
            steps.map(|k| Some(mid - k * range)),
        )
    };
    let (fr, fs) = around(p, [0.382, 0.618, 1.0]);
    let (cr, cs) = around(c, [1.1 / 12.0, 1.1 / 6.0, 1.1 / 4.0]);
    let pw = (h + l + 2.0 * cur_open) / 4.0;
    let x = if c < o {
        h + 2.0 * l + c
    } else if c > o {
        2.0 * h + l + c
    } else {
        h + l + 2.0 * c
    };
    vec![
        make(
            "Classic",
            p,
            [Some(2.0 * p - l), Some(p + range), Some(p + 2.0 * range)],
            [Some(2.0 * p - h), Some(p - range), Some(p - 2.0 * range)],
        ),
        make("Fibonacci", p, fr, fs),
        make("Camarilla", p, cr, cs),
        make(
            "Woodie",
            pw,
            [
                Some(2.0 * pw - l),
                Some(pw + range),
                Some(h + 2.0 * (pw - l)),
            ],
            [
                Some(2.0 * pw - h),
                Some(pw - range),
                Some(l - 2.0 * (h - pw)),
            ],
        ),
        make(
            "DM",
            x / 4.0,
            [Some(x / 2.0 - l), None, None],
            [Some(x / 2.0 - h), None, None],
        ),
    ]
}

/// 樞軸基準期別（比照 TradingView 技術分析頁）：
/// 1/5/15 分 → 前一交易日；30 分～4 小時 → 前一週；日線 → 前一月；週/月線 → 前一年。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PivotPeriod {
    Day,
    Week,
    Month,
    Year,
}

impl PivotPeriod {
    fn for_interval(interval: &str) -> Self {
        match interval {
            "1m" | "5m" | "15m" => Self::Day,
            "30m" | "60m" | "1h" | "4h" => Self::Week,
            "1wk" | "1mo" => Self::Year,
            _ => Self::Month,
        }
    }
    /// 同一期別的 K 線有相同 key，且 key 隨時間遞增
    fn key(self, unix: i64) -> i64 {
        let et = eastern::to_eastern(unix);
        match self {
            Self::Day => et.days,
            Self::Week => eastern::week_start_days(et.days),
            Self::Month => et.year * 12 + et.month as i64,
            Self::Year => et.year,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Day => "前一交易日",
            Self::Week => "前一週",
            Self::Month => "前一月",
            Self::Year => "前一年",
        }
    }
}

/// 樞軸基準：最後一根 K 線所屬期別的「前一期」。回傳（前一期聚合、本期開盤、說明）。
/// `daily_candles` 供分鐘/小時週期使用；Some(&[]) 表示抓取失敗，不以盤中資料冒充；
/// None 時由 `candles` 自行聚合。只取早於最後一根期別的資料，回放不會看到未來。
fn pivot_basis(
    candles: &[Candle],
    interval: &str,
    daily_candles: Option<&[Candle]>,
) -> (Option<(Candle, f64)>, String) {
    let Some(last) = candles.last() else {
        return (None, "樞軸資料不足：無 K 線資料".to_string());
    };
    let period = PivotPeriod::for_interval(interval);
    let source = match daily_candles {
        Some(daily) if is_intraday_interval(interval) => daily,
        _ => candles,
    };
    let current = period.key(last.time);
    let mut basis: Option<(i64, Candle)> = None;
    for c in source {
        let key = period.key(c.time);
        if key >= current {
            break;
        }
        match &mut basis {
            Some((k, agg)) if *k == key => {
                agg.high = agg.high.max(c.high);
                agg.low = agg.low.min(c.low);
                agg.close = c.close;
                agg.volume = sum_volume(agg.volume, c.volume);
            }
            _ => basis = Some((key, *c)),
        }
    }
    let Some((_, basis)) = basis else {
        return (
            None,
            format!("樞軸資料不足：無{}資料可作基準", period.label()),
        );
    };
    let cur_open = source
        .iter()
        .chain(candles)
        .find(|c| period.key(c.time) == current)
        .map_or(last.open, |c| c.open);
    let date = eastern::eastern_date_string(basis.time);
    (
        Some((basis, cur_open)),
        format!("樞軸基準：{}（{date} 起，美東）", period.label()),
    )
}

/// 完整技術評級。`daily_candles` 見 pivot_basis 說明。
pub fn technical_rating_for(
    candles: &[Candle],
    interval: &str,
    daily_candles: Option<&[Candle]>,
) -> TechnicalRating {
    let cl = closes(candles);
    let osc_rows = oscillator_rows(candles);
    let ma = ma_rows(candles);
    let osc = gauge_from(&osc_rows);
    let mag = gauge_from(&ma);
    // 摘要只平均有效儀表；兩者皆資料不足則摘要也資料不足。計數仍合計。
    let summary_score = match (osc.score, mag.score) {
        (Some(a), Some(b)) => Some((a + b) / 2.0),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let summary = Gauge {
        label: match summary_score {
            Some(s) => label_for(s).to_string(),
            None => "資料不足".to_string(),
        },
        score: summary_score,
        buy: osc.buy + mag.buy,
        neutral: osc.neutral + mag.neutral,
        sell: osc.sell + mag.sell,
    };
    let (basis, pivot_note) = pivot_basis(candles, interval, daily_candles);
    let pivots = basis
        .map(|(c, open)| pivot_points(&c, open))
        .unwrap_or_default();
    TechnicalRating {
        oscillators: osc,
        moving_averages: mag,
        summary,
        oscillator_rows: osc_rows,
        ma_rows: ma,
        pivots,
        pivot_note,
        pivot_basis_time: basis.map(|(c, _)| c.time),
        price: cl.last().cloned(),
        data_time: candles.last().map(|c| c.time),
    }
}

/// 日線規則的簡便入口。
pub fn technical_rating(candles: &[Candle]) -> TechnicalRating {
    technical_rating_for(candles, "1d", None)
}
