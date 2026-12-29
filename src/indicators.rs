//! 技術指標計算。全部回傳與輸入等長的 Vec<Option<f64>>，資料不足處為 None。
use crate::eastern;
use crate::models::{sum_volume, Candle};

pub fn closes(c: &[Candle]) -> Vec<f64> {
    c.iter().map(|x| x.close).collect()
}

pub fn sma(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if period == 0 || values.len() < period {
        return out;
    }
    let mut sum: f64 = values[..period].iter().sum();
    out[period - 1] = Some(sum / period as f64);
    for i in period..values.len() {
        sum += values[i] - values[i - period];
        out[i] = Some(sum / period as f64);
    }
    out
}

/// EMA，Pine/TradingView 式首值遞迴種子：out[0] = values[0]，
/// 之後 out[i] = values[i]*k + out[i-1]*(1-k)，k = 2/(period+1)。
/// 注意：首值種子使前段數值受起點影響；儀表均線列另要求根數 >= period 才計票。
pub fn ema(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if period == 0 || values.is_empty() {
        return out;
    }
    let k = 2.0 / (period as f64 + 1.0);
    let mut prev = values[0];
    out[0] = Some(prev);
    for i in 1..values.len() {
        prev = values[i] * k + prev * (1.0 - k);
        out[i] = Some(prev);
    }
    out
}

/// Wilder 平滑（RSI/ADX/ATR 用）
fn wilder(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if period == 0 || values.len() < period {
        return out;
    }
    let mut prev: f64 = values[..period].iter().sum::<f64>() / period as f64;
    out[period - 1] = Some(prev);
    for i in period..values.len() {
        prev = (prev * (period as f64 - 1.0) + values[i]) / period as f64;
        out[i] = Some(prev);
    }
    out
}

/// RSI（Wilder）。第一個值在第 period 根（index=period）
pub fn rsi(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if period == 0 || values.len() <= period {
        return out;
    }
    let mut gains = Vec::with_capacity(values.len() - 1);
    let mut losses = Vec::with_capacity(values.len() - 1);
    for i in 1..values.len() {
        let d = values[i] - values[i - 1];
        gains.push(d.max(0.0));
        losses.push((-d).max(0.0));
    }
    let ag = wilder(&gains, period);
    let al = wilder(&losses, period);
    for i in 0..gains.len() {
        if let (Some(g), Some(l)) = (ag[i], al[i]) {
            out[i + 1] = Some(if l == 0.0 {
                if g == 0.0 {
                    50.0
                } else {
                    100.0
                }
            } else {
                100.0 - 100.0 / (1.0 + g / l)
            });
        }
    }
    out
}

pub struct Macd {
    pub macd: Vec<Option<f64>>,
    pub signal: Vec<Option<f64>>,
    pub hist: Vec<Option<f64>>,
}

pub fn macd(values: &[f64], fast: usize, slow: usize, signal_period: usize) -> Macd {
    let ef = ema(values, fast);
    let es = ema(values, slow);
    let mut line = vec![None; values.len()];
    for i in 0..values.len() {
        if let (Some(f), Some(s)) = (ef[i], es[i]) {
            line[i] = Some(f - s);
        }
    }
    // signal = macd 線的 EMA（只取有值段）
    let start = line
        .iter()
        .position(|x| x.is_some())
        .unwrap_or(values.len());
    let tail: Vec<f64> = line[start..].iter().map(|x| x.unwrap_or(0.0)).collect();
    let sig_tail = ema(&tail, signal_period);
    let mut signal = vec![None; values.len()];
    let mut hist = vec![None; values.len()];
    for (j, v) in sig_tail.iter().enumerate() {
        if let Some(s) = v {
            signal[start + j] = Some(*s);
            if let Some(m) = line[start + j] {
                hist[start + j] = Some(m - s);
            }
        }
    }
    Macd {
        macd: line,
        signal,
        hist,
    }
}

pub struct Bollinger {
    pub mid: Vec<Option<f64>>,
    pub upper: Vec<Option<f64>>,
    pub lower: Vec<Option<f64>>,
}

pub fn bollinger(values: &[f64], period: usize, mult: f64) -> Bollinger {
    let mid = sma(values, period);
    let mut upper = vec![None; values.len()];
    let mut lower = vec![None; values.len()];
    if period > 0 {
        for i in period.saturating_sub(1)..values.len() {
            if let Some(m) = mid[i] {
                let var: f64 = values[i + 1 - period..=i]
                    .iter()
                    .map(|v| (v - m).powi(2))
                    .sum::<f64>()
                    / period as f64;
                let sd = var.sqrt();
                upper[i] = Some(m + mult * sd);
                lower[i] = Some(m - mult * sd);
            }
        }
    }
    Bollinger { mid, upper, lower }
}

pub struct Envelope {
    pub mid: Vec<Option<f64>>,
    pub upper: Vec<Option<f64>>,
    pub lower: Vec<Option<f64>>,
}

/// Envelope 包絡線：SMA ± pct%
pub fn envelope(values: &[f64], period: usize, pct: f64) -> Envelope {
    let mid = sma(values, period);
    let f = pct / 100.0;
    let upper = mid.iter().map(|m| m.map(|v| v * (1.0 + f))).collect();
    let lower = mid.iter().map(|m| m.map(|v| v * (1.0 - f))).collect();
    Envelope { mid, upper, lower }
}

/// VWAP，依美東當地日期每日重置（逐根換算，DST 正確，不用固定 gmtoffset）。
/// 只適用分鐘/小時週期；日線以上由 bundle 停用並提示。
pub fn vwap(candles: &[Candle]) -> Vec<Option<f64>> {
    let mut out = vec![None; candles.len()];
    let mut cum_pv = 0.0;
    let mut cum_v = 0.0;
    let mut cur_day: Option<i64> = None;
    for (i, c) in candles.iter().enumerate() {
        let day = eastern::to_eastern(c.time).days;
        if cur_day != Some(day) {
            cur_day = Some(day);
            cum_pv = 0.0;
            cum_v = 0.0;
        }
        // 未知量（None）不參與加權，不可當 0 冒充零成交
        if let Some(v) = c.volume {
            let tp = (c.high + c.low + c.close) / 3.0;
            cum_pv += tp * v;
            cum_v += v;
        }
        if cum_v > 0.0 {
            out[i] = Some(cum_pv / cum_v);
        }
    }
    out
}

pub struct Stochastic {
    pub k: Vec<Option<f64>>,
    pub d: Vec<Option<f64>>,
}

/// Stochastic %K(period) 經 smooth_k 平滑，%D 為 %K 的 SMA(smooth_d)
pub fn stochastic(
    candles: &[Candle],
    period: usize,
    smooth_k: usize,
    smooth_d: usize,
) -> Stochastic {
    let n = candles.len();
    let mut raw = vec![None; n];
    if period > 0 && n >= period {
        for i in period - 1..n {
            let win = &candles[i + 1 - period..=i];
            let hh = win.iter().map(|c| c.high).fold(f64::MIN, f64::max);
            let ll = win.iter().map(|c| c.low).fold(f64::MAX, f64::min);
            raw[i] = Some(if (hh - ll).abs() < f64::EPSILON {
                50.0
            } else {
                (candles[i].close - ll) / (hh - ll) * 100.0
            });
        }
    }
    let k = smooth_option(&raw, smooth_k);
    let d = smooth_option(&k, smooth_d);
    Stochastic { k, d }
}

fn smooth_option(values: &[Option<f64>], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if period <= 1 {
        return values.to_vec();
    }
    for i in 0..values.len() {
        if i + 1 >= period {
            let win = &values[i + 1 - period..=i];
            if win.iter().all(|v| v.is_some()) {
                out[i] = Some(win.iter().map(|v| v.unwrap()).sum::<f64>() / period as f64);
            }
        }
    }
    out
}

pub fn cci(candles: &[Candle], period: usize) -> Vec<Option<f64>> {
    let n = candles.len();
    let mut out = vec![None; n];
    if period == 0 || n < period {
        return out;
    }
    let tp: Vec<f64> = candles
        .iter()
        .map(|c| (c.high + c.low + c.close) / 3.0)
        .collect();
    let ma = sma(&tp, period);
    for i in period - 1..n {
        if let Some(m) = ma[i] {
            let md: f64 = tp[i + 1 - period..=i]
                .iter()
                .map(|v| (v - m).abs())
                .sum::<f64>()
                / period as f64;
            out[i] = Some(if md == 0.0 {
                0.0
            } else {
                (tp[i] - m) / (0.015 * md)
            });
        }
    }
    out
}

pub struct Adx {
    pub adx: Vec<Option<f64>>,
    pub plus_di: Vec<Option<f64>>,
    pub minus_di: Vec<Option<f64>>,
}

pub fn adx(candles: &[Candle], period: usize) -> Adx {
    let n = candles.len();
    let mut out_adx = vec![None; n];
    let mut plus_di = vec![None; n];
    let mut minus_di = vec![None; n];
    if period == 0 || n <= period * 2 {
        return Adx {
            adx: out_adx,
            plus_di,
            minus_di,
        };
    }
    let mut tr = Vec::with_capacity(n - 1);
    let mut pdm = Vec::with_capacity(n - 1);
    let mut mdm = Vec::with_capacity(n - 1);
    for i in 1..n {
        let (c, p) = (&candles[i], &candles[i - 1]);
        tr.push(
            (c.high - c.low)
                .max((c.high - p.close).abs())
                .max((c.low - p.close).abs()),
        );
        let up = c.high - p.high;
        let down = p.low - c.low;
        pdm.push(if up > down && up > 0.0 { up } else { 0.0 });
        mdm.push(if down > up && down > 0.0 { down } else { 0.0 });
    }
    let str_ = wilder(&tr, period);
    let sp = wilder(&pdm, period);
    let sm = wilder(&mdm, period);
    let mut dx = vec![None; n - 1];
    for i in 0..n - 1 {
        if let (Some(t), Some(p), Some(m)) = (str_[i], sp[i], sm[i]) {
            if t > 0.0 {
                let pdi = 100.0 * p / t;
                let mdi = 100.0 * m / t;
                plus_di[i + 1] = Some(pdi);
                minus_di[i + 1] = Some(mdi);
                let denom = pdi + mdi;
                dx[i] = Some(if denom == 0.0 {
                    0.0
                } else {
                    100.0 * (pdi - mdi).abs() / denom
                });
            }
        }
    }
    // ADX = DX 的 Wilder 平滑（取有值段）
    let start = dx.iter().position(|x| x.is_some()).unwrap_or(n - 1);
    let tail: Vec<f64> = dx[start..].iter().map(|x| x.unwrap_or(0.0)).collect();
    let smoothed = wilder(&tail, period);
    for (j, v) in smoothed.iter().enumerate() {
        if v.is_some() {
            out_adx[start + j + 1] = *v;
        }
    }
    Adx {
        adx: out_adx,
        plus_di,
        minus_di,
    }
}

pub fn atr(candles: &[Candle], period: usize) -> Vec<Option<f64>> {
    let n = candles.len();
    let mut out = vec![None; n];
    if period == 0 || n <= period {
        return out;
    }
    let mut tr = Vec::with_capacity(n - 1);
    for i in 1..n {
        let (c, p) = (&candles[i], &candles[i - 1]);
        tr.push(
            (c.high - c.low)
                .max((c.high - p.close).abs())
                .max((c.low - p.close).abs()),
        );
    }
    let s = wilder(&tr, period);
    out[1..].copy_from_slice(&s);
    out
}

pub fn obv(candles: &[Candle]) -> Vec<Option<f64>> {
    let mut out = vec![None; candles.len()];
    let mut acc = 0.0;
    for i in 0..candles.len() {
        if i > 0 {
            // 未知量不增減 OBV（累計值維持，不冒充零量）
            if let Some(v) = candles[i].volume {
                if candles[i].close > candles[i - 1].close {
                    acc += v;
                } else if candles[i].close < candles[i - 1].close {
                    acc -= v;
                }
            }
        }
        out[i] = Some(acc);
    }
    out
}

/// Awesome Oscillator：SMA5(中點) - SMA34(中點)
pub fn awesome_oscillator(candles: &[Candle]) -> Vec<Option<f64>> {
    let mid: Vec<f64> = candles.iter().map(|c| (c.high + c.low) / 2.0).collect();
    let fast = sma(&mid, 5);
    let slow = sma(&mid, 34);
    (0..candles.len())
        .map(|i| match (fast[i], slow[i]) {
            (Some(f), Some(s)) => Some(f - s),
            _ => None,
        })
        .collect()
}

pub fn momentum(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if period > 0 {
        for i in period..values.len() {
            out[i] = Some(values[i] - values[i - period]);
        }
    }
    out
}

/// Stochastic RSI Fast：RSI(period) 的 Stochastic，%K 平滑 smooth_k、%D 平滑 smooth_d
pub fn stoch_rsi(
    values: &[f64],
    rsi_period: usize,
    stoch_period: usize,
    smooth_k: usize,
    smooth_d: usize,
) -> Stochastic {
    let r = rsi(values, rsi_period);
    let n = values.len();
    let mut raw = vec![None; n];
    if stoch_period > 0 {
        for i in 0..n {
            if i + 1 >= stoch_period {
                let win = &r[i + 1 - stoch_period..=i];
                if win.iter().all(|v| v.is_some()) {
                    let vals: Vec<f64> = win.iter().map(|v| v.unwrap()).collect();
                    let hh = vals.iter().cloned().fold(f64::MIN, f64::max);
                    let ll = vals.iter().cloned().fold(f64::MAX, f64::min);
                    raw[i] = Some(if (hh - ll).abs() < f64::EPSILON {
                        0.0
                    } else {
                        (vals[vals.len() - 1] - ll) / (hh - ll) * 100.0
                    });
                }
            }
        }
    }
    let k = smooth_option(&raw, smooth_k);
    let d = smooth_option(&k, smooth_d);
    Stochastic { k, d }
}

pub fn williams_r(candles: &[Candle], period: usize) -> Vec<Option<f64>> {
    let n = candles.len();
    let mut out = vec![None; n];
    if period == 0 || n < period {
        return out;
    }
    for i in period - 1..n {
        let win = &candles[i + 1 - period..=i];
        let hh = win.iter().map(|c| c.high).fold(f64::MIN, f64::max);
        let ll = win.iter().map(|c| c.low).fold(f64::MAX, f64::min);
        out[i] = Some(if (hh - ll).abs() < f64::EPSILON {
            -50.0
        } else {
            (hh - candles[i].close) / (hh - ll) * -100.0
        });
    }
    out
}

/// Bull Bear Power：(High-EMA13)+(Low-EMA13)
pub fn bull_bear_power(candles: &[Candle], period: usize) -> Vec<Option<f64>> {
    let e = ema(&closes(candles), period);
    (0..candles.len())
        .map(|i| e[i].map(|v| (candles[i].high - v) + (candles[i].low - v)))
        .collect()
}

/// Ultimate Oscillator(7,14,28)
pub fn ultimate_oscillator(candles: &[Candle]) -> Vec<Option<f64>> {
    let n = candles.len();
    let mut out = vec![None; n];
    if n < 29 {
        return out;
    }
    let mut bp = vec![0.0; n];
    let mut tr = vec![0.0; n];
    for i in 1..n {
        let (c, p) = (&candles[i], &candles[i - 1]);
        let min_lp = c.low.min(p.close);
        let max_hp = c.high.max(p.close);
        bp[i] = c.close - min_lp;
        tr[i] = max_hp - min_lp;
    }
    let avg = |i: usize, p: usize| -> Option<f64> {
        if i + 1 < p {
            return None;
        }
        let b: f64 = bp[i + 1 - p..=i].iter().sum();
        let t: f64 = tr[i + 1 - p..=i].iter().sum();
        if t == 0.0 {
            None
        } else {
            Some(b / t)
        }
    };
    for (i, slot) in out.iter_mut().enumerate().skip(28) {
        if let (Some(a7), Some(a14), Some(a28)) = (avg(i, 7), avg(i, 14), avg(i, 28)) {
            *slot = Some(100.0 * (4.0 * a7 + 2.0 * a14 + a28) / 7.0);
        }
    }
    out
}

/// VWMA(period)：成交量加權移動平均
pub fn vwma(candles: &[Candle], period: usize) -> Vec<Option<f64>> {
    let n = candles.len();
    let mut out = vec![None; n];
    if period == 0 || n < period {
        return out;
    }
    for i in period - 1..n {
        let win = &candles[i + 1 - period..=i];
        // 窗內任一成交量未知回 None，不把未知量當 0 權重冒充（v0.1.4）
        if win.iter().any(|c| c.volume.is_none()) {
            continue;
        }
        let v: f64 = win.iter().filter_map(|c| c.volume).sum();
        if v > 0.0 {
            out[i] = Some(
                win.iter()
                    .filter_map(|c| c.volume.map(|vol| c.close * vol))
                    .sum::<f64>()
                    / v,
            );
        }
    }
    out
}

/// Hull MA(period)：WMA(2*WMA(p/2)-WMA(p), sqrt(p))
pub fn hull_ma(values: &[f64], period: usize) -> Vec<Option<f64>> {
    fn wma(values: &[f64], period: usize) -> Vec<Option<f64>> {
        let mut out = vec![None; values.len()];
        if period == 0 || values.len() < period {
            return out;
        }
        let denom: f64 = (1..=period).sum::<usize>() as f64;
        for i in period - 1..values.len() {
            let mut s = 0.0;
            for j in 0..period {
                s += values[i + 1 - period + j] * (j + 1) as f64;
            }
            out[i] = Some(s / denom);
        }
        out
    }
    let half = (period / 2).max(1);
    let sqrt_p = (period as f64).sqrt().round() as usize;
    let w_half = wma(values, half);
    let w_full = wma(values, period);
    let mut diff: Vec<Option<f64>> = vec![None; values.len()];
    for i in 0..values.len() {
        if let (Some(h), Some(f)) = (w_half[i], w_full[i]) {
            diff[i] = Some(2.0 * h - f);
        }
    }
    // 對 diff 的有值段做 WMA
    let start = diff
        .iter()
        .position(|x| x.is_some())
        .unwrap_or(values.len());
    let tail: Vec<f64> = diff[start..].iter().map(|x| x.unwrap_or(0.0)).collect();
    let smoothed = wma(&tail, sqrt_p.max(1));
    let mut out = vec![None; values.len()];
    for (j, v) in smoothed.iter().enumerate() {
        out[start + j] = *v;
    }
    out
}

/// Ichimoku 基準線（Kijun）：(26 根最高+最低)/2
pub fn ichimoku_base(candles: &[Candle], period: usize) -> Vec<Option<f64>> {
    let n = candles.len();
    let mut out = vec![None; n];
    if period == 0 || n < period {
        return out;
    }
    for i in period - 1..n {
        let win = &candles[i + 1 - period..=i];
        let hh = win.iter().map(|c| c.high).fold(f64::MIN, f64::max);
        let ll = win.iter().map(|c| c.low).fold(f64::MAX, f64::min);
        out[i] = Some((hh + ll) / 2.0);
    }
    out
}

/// Heikin Ashi 轉換
pub fn heikin_ashi(candles: &[Candle]) -> Vec<Candle> {
    let mut out = Vec::with_capacity(candles.len());
    let mut prev_open = 0.0;
    let mut prev_close = 0.0;
    for (i, c) in candles.iter().enumerate() {
        let ha_close = (c.open + c.high + c.low + c.close) / 4.0;
        let ha_open = if i == 0 {
            (c.open + c.close) / 2.0
        } else {
            (prev_open + prev_close) / 2.0
        };
        let ha_high = c.high.max(ha_open).max(ha_close);
        let ha_low = c.low.min(ha_open).min(ha_close);
        out.push(Candle {
            time: c.time,
            open: ha_open,
            high: ha_high,
            low: ha_low,
            close: ha_close,
            volume: c.volume,
        });
        prev_open = ha_open;
        prev_close = ha_close;
    }
    out
}

/// 把細週期 K 線聚合成粗週期（依 UTC 時間桶對齊；4 小時線請用 aggregate_4h_eastern）
pub fn aggregate(candles: &[Candle], bucket_secs: i64) -> Vec<Candle> {
    aggregate_with_offset(candles, bucket_secs, 0)
}

/// 依固定時區偏移對齊桶（通用工具；美東 4 小時聚合不用此函數，固定偏移跨 DST 會錯位）
pub fn aggregate_with_offset(
    candles: &[Candle],
    bucket_secs: i64,
    offset_secs: i64,
) -> Vec<Candle> {
    let mut out: Vec<Candle> = Vec::new();
    for c in candles {
        let bucket = (c.time + offset_secs).div_euclid(bucket_secs) * bucket_secs - offset_secs;
        match out.last_mut() {
            Some(last) if last.time == bucket => {
                last.high = last.high.max(c.high);
                last.low = last.low.min(c.low);
                last.close = c.close;
                last.volume = sum_volume(last.volume, c.volume);
            }
            _ => out.push(Candle { time: bucket, ..*c }),
        }
    }
    out
}

/// 4 小時聚合（美東當地時間逐根換算，跨 DST 歷史正確）：
/// 只取正規盤 K 線（交易日 09:30 <= t < 收盤 ET；週末/假日全排除，
/// 提早收盤日 13:00 後排除、當日僅第一桶），盤前盤後不入桶；
/// 每日兩桶錨定 09:30 與 13:30 ET，桶時間為桶起點的 unix 秒。
/// 輸入須依時間排序（Yahoo 60m 資料已排序）。
pub fn aggregate_4h_eastern(candles: &[Candle]) -> Vec<Candle> {
    const OPEN: i64 = 9 * 3600 + 30 * 60; // 09:30 ET
    const MID: i64 = 13 * 3600 + 30 * 60; // 13:30 ET
    let mut out: Vec<Candle> = Vec::new();
    for c in candles {
        let et = eastern::to_eastern(c.time);
        let Some(close) = eastern::regular_session_close_secs(et.days) else {
            continue; // 週末/假日不入 4h 桶
        };
        if et.secs_of_day < OPEN || et.secs_of_day >= close {
            continue; // 盤前盤後/提早收盤後不入 4h 桶
        }
        let bucket_start = if et.secs_of_day < MID { OPEN } else { MID };
        let bucket = eastern::eastern_to_unix(et.days, bucket_start);
        match out.last_mut() {
            Some(last) if last.time == bucket => {
                last.high = last.high.max(c.high);
                last.low = last.low.min(c.low);
                last.close = c.close;
                last.volume = sum_volume(last.volume, c.volume);
            }
            _ => out.push(Candle { time: bucket, ..*c }),
        }
    }
    out
}

pub fn last_some(values: &[Option<f64>]) -> Option<f64> {
    values.iter().rev().find_map(|v| *v)
}

pub fn prev_some(values: &[Option<f64>]) -> Option<f64> {
    let mut seen = 0;
    for v in values.iter().rev() {
        if v.is_some() {
            seen += 1;
            if seen == 2 {
                return *v;
            }
        }
    }
    None
}
