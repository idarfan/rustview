//! 依 IndicatorSettings 把指標算成前端可直接畫的線群。
use crate::indicators::*;
use crate::models::{
    BandData, Candle, IndicatorBundle, IndicatorSettings, PaneData, SeriesLine, SeriesPoint,
};

/// 圖例參數格式：2.5 -> "2.5"、2.0 -> "2"（比照 TradingView 圖例）
fn fmt_param(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn line(name: &str, candles: &[Candle], values: &[Option<f64>]) -> SeriesLine {
    SeriesLine {
        name: name.to_string(),
        points: candles
            .iter()
            .zip(values.iter())
            .filter_map(|(c, v)| {
                v.map(|value| SeriesPoint {
                    time: c.time,
                    value,
                })
            })
            .collect(),
    }
}

/// VWAP 只在分鐘/小時週期有效
pub fn is_intraday_interval(interval: &str) -> bool {
    matches!(interval, "1m" | "5m" | "15m" | "30m" | "60m" | "1h" | "4h")
}

/// 未知週期時由 K 線間距推測（analyze 未傳 interval 的備援；只分盤中/日線以上）
pub fn infer_interval(candles: &[Candle]) -> &'static str {
    if candles.len() >= 2 {
        let mut diffs: Vec<i64> = candles
            .windows(2)
            .map(|w| w[1].time - w[0].time)
            .filter(|d| *d > 0)
            .collect();
        if !diffs.is_empty() {
            diffs.sort_unstable();
            let median = diffs[diffs.len() / 2];
            // 4h 桶間距最長隔夜約 20h；日線間距 >= 1 天。用 12h 分界。
            return if median <= 12 * 3600 { "60m" } else { "1d" };
        }
    }
    "1d"
}

pub fn build_bundle(candles: &[Candle], s: &IndicatorSettings, interval: &str) -> IndicatorBundle {
    let cl = closes(candles);
    let mut bundle = IndicatorBundle::default();
    let mut last = |name: &str, values: &[Option<f64>]| {
        if let Some(v) = last_some(values) {
            bundle.last_values.push((name.to_string(), v));
        }
    };

    if s.ma {
        for p in &s.ma_periods {
            let v = sma(&cl, *p);
            last(&format!("MA{p}"), &v);
            bundle.overlay.push(line(&format!("MA{p}"), candles, &v));
        }
    }
    if s.ema {
        for p in &s.ema_periods {
            let v = ema(&cl, *p);
            last(&format!("EMA{p}"), &v);
            bundle.overlay.push(line(&format!("EMA{p}"), candles, &v));
        }
    }
    if s.bollinger {
        let b = bollinger(&cl, s.bollinger_period, s.bollinger_mult);
        bundle.bands.push(BandData {
            name: "BB".into(),
            label: format!(
                "BB {} {} close",
                s.bollinger_period,
                fmt_param(s.bollinger_mult)
            ),
            upper: line("", candles, &b.upper).points,
            mid: line("", candles, &b.mid).points,
            lower: line("", candles, &b.lower).points,
        });
    }
    if s.envelope {
        let e = envelope(&cl, s.envelope_period, s.envelope_pct);
        bundle.bands.push(BandData {
            name: "Env".into(),
            label: format!(
                "Env {} {} close",
                s.envelope_period,
                fmt_param(s.envelope_pct)
            ),
            upper: line("", candles, &e.upper).points,
            mid: line("", candles, &e.mid).points,
            lower: line("", candles, &e.lower).points,
        });
    }
    if s.vwap {
        if is_intraday_interval(interval) {
            let v = vwap(candles);
            last("VWAP", &v);
            bundle.overlay.push(line("VWAP", candles, &v));
        } else {
            bundle
                .warnings
                .push("VWAP 僅適用分鐘/小時週期，日線以上已停用".to_string());
        }
    }

    if s.rsi {
        let r7 = rsi(&cl, 7);
        let r14 = rsi(&cl, 14);
        last("RSI7", &r7);
        last("RSI14", &r14);
        bundle.panes.push(PaneData {
            name: "RSI".into(),
            lines: vec![line("RSI7", candles, &r7), line("RSI14", candles, &r14)],
            guides: vec![30.0, 50.0, 70.0],
            histogram: None,
        });
    }
    if s.macd {
        let m = macd(&cl, 12, 26, 9);
        last("MACD", &m.macd);
        last("MACD Signal", &m.signal);
        bundle.panes.push(PaneData {
            name: "MACD".into(),
            lines: vec![
                line("MACD", candles, &m.macd),
                line("Signal", candles, &m.signal),
            ],
            guides: vec![0.0],
            histogram: Some(line("Hist", candles, &m.hist)),
        });
    }
    if s.stochastic {
        let st = stochastic(candles, 14, 3, 3);
        last("Stoch %K", &st.k);
        last("Stoch %D", &st.d);
        bundle.panes.push(PaneData {
            name: "Stochastic".into(),
            lines: vec![line("%K", candles, &st.k), line("%D", candles, &st.d)],
            guides: vec![20.0, 80.0],
            histogram: None,
        });
    }
    if s.cci {
        let v = cci(candles, 20);
        last("CCI20", &v);
        bundle.panes.push(PaneData {
            name: "CCI".into(),
            lines: vec![line("CCI20", candles, &v)],
            guides: vec![-100.0, 0.0, 100.0],
            histogram: None,
        });
    }
    if s.adx {
        let a = adx(candles, 14);
        last("ADX", &a.adx);
        last("+DI", &a.plus_di);
        last("-DI", &a.minus_di);
        bundle.panes.push(PaneData {
            name: "ADX".into(),
            lines: vec![
                line("ADX", candles, &a.adx),
                line("+DI", candles, &a.plus_di),
                line("-DI", candles, &a.minus_di),
            ],
            guides: vec![20.0],
            histogram: None,
        });
    }
    if s.atr {
        let v = atr(candles, 14);
        last("ATR14", &v);
        bundle.panes.push(PaneData {
            name: "ATR".into(),
            lines: vec![line("ATR14", candles, &v)],
            guides: vec![],
            histogram: None,
        });
    }
    if s.obv {
        let v = obv(candles);
        last("OBV", &v);
        bundle.panes.push(PaneData {
            name: "OBV".into(),
            lines: vec![line("OBV", candles, &v)],
            guides: vec![],
            histogram: None,
        });
    }
    bundle
}
