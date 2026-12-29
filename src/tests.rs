use crate::bundle::build_bundle;
use crate::db::Db;
use crate::eastern;
use crate::indicators::*;
use crate::models::{Candle, IndicatorSettings};
use crate::rating::*;
use crate::yahoo::*;

fn candle(time: i64, o: f64, h: f64, l: f64, c: f64, v: f64) -> Candle {
    Candle {
        time,
        open: o,
        high: h,
        low: l,
        close: c,
        volume: Some(v),
    }
}

fn series_candles(closes: &[f64]) -> Vec<Candle> {
    closes
        .iter()
        .enumerate()
        .map(|(i, c)| {
            candle(
                i as i64 * 86_400,
                *c,
                c + 1.0,
                c - 1.0,
                *c,
                1000.0 + i as f64,
            )
        })
        .collect()
}

fn approx(a: Option<f64>, b: f64) {
    let v = a.expect("expected Some");
    assert!((v - b).abs() < 1e-6, "{v} != {b}");
}

#[test]
fn sma_ema_hand_calc() {
    let v = vec![1.0, 2.0, 3.0, 4.0, 5.0];
    let s = sma(&v, 3);
    assert_eq!(s[0], None);
    approx(s[2], 2.0);
    approx(s[4], 4.0);
    // EMA Pine 首值種子：out[0]=1, k=0.5
    let e = ema(&v, 3);
    approx(e[0], 1.0);
    approx(e[1], 1.5); // 2*0.5+1*0.5
    approx(e[2], 2.25); // 3*0.5+1.5*0.5
    approx(e[3], 3.125);
    approx(e[4], 4.0625);
}

#[test]
fn rsi_wilder_hand_calc() {
    // gains [2,0,2] losses [0,1,0], period 2
    let r = rsi(&[10.0, 12.0, 11.0, 13.0], 2);
    approx(r[2], 100.0 - 100.0 / 3.0); // avg gain 1, avg loss 0.5
    approx(r[3], 100.0 - 100.0 / 7.0); // avg gain 1.5, avg loss 0.25
}

#[test]
fn rsi7_and_rsi14_both_computed_and_differ() {
    let closes: Vec<f64> = (0..80)
        .map(|i| 100.0 + (i as f64 * 0.7).sin() * 8.0 + i as f64 * 0.15)
        .collect();
    let r7 = last_some(&rsi(&closes, 7)).unwrap();
    let r14 = last_some(&rsi(&closes, 14)).unwrap();
    assert!((0.0..=100.0).contains(&r7));
    assert!((0.0..=100.0).contains(&r14));
    assert!((r7 - r14).abs() > 0.01, "RSI7 {r7} RSI14 {r14} 不應相同");
    // 單調上漲 RSI=100，下跌=0
    let up: Vec<f64> = (0..30).map(|i| i as f64).collect();
    approx(last_some(&rsi(&up, 14)), 100.0);
    let down: Vec<f64> = (0..30).map(|i| (30 - i) as f64).collect();
    approx(last_some(&rsi(&down, 7)), 0.0);
}

#[test]
fn macd_constant_is_zero() {
    let m = macd(&vec![50.0; 60], 12, 26, 9);
    approx(last_some(&m.macd), 0.0);
    approx(last_some(&m.hist), 0.0);
}

#[test]
fn bollinger_and_envelope_hand_calc() {
    // 經典範例：平均 5、母體標準差 2
    let b = bollinger(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0], 8, 2.0);
    approx(b.mid[7], 5.0);
    approx(b.upper[7], 9.0);
    approx(b.lower[7], 1.0);
    // Envelope：SMA2=105，±2.5%
    let e = envelope(&[100.0, 110.0], 2, 2.5);
    approx(e.mid[1], 105.0);
    approx(e.upper[1], 107.625);
    approx(e.lower[1], 102.375);
}

#[test]
fn vwap_resets_daily() {
    let candles = vec![
        candle(0, 10.0, 12.0, 9.0, 12.0, 100.0),      // tp=11
        candle(3600, 12.0, 15.0, 12.0, 15.0, 300.0),  // tp=14
        candle(86_400, 20.0, 21.0, 18.0, 21.0, 50.0), // 次日 tp=20
    ];
    let v = vwap(&candles);
    approx(v[0], 11.0);
    approx(v[1], (11.0 * 100.0 + 14.0 * 300.0) / 400.0);
    approx(v[2], 20.0);
}

#[test]
fn stochastic_cci_williams_ranges() {
    let closes: Vec<f64> = (0..60)
        .map(|i| 100.0 + (i as f64 * 0.5).sin() * 10.0)
        .collect();
    let candles = series_candles(&closes);
    let st = stochastic(&candles, 14, 3, 3);
    let k = last_some(&st.k).unwrap();
    assert!((0.0..=100.0).contains(&k));
    assert!(last_some(&cci(&candles, 20)).is_some());
    let w = last_some(&williams_r(&candles, 14)).unwrap();
    assert!((-100.0..=0.0).contains(&w));
}

#[test]
fn adx_atr_obv() {
    let closes: Vec<f64> = (0..80).map(|i| 100.0 + i as f64 * 0.5).collect();
    let candles = series_candles(&closes);
    let a = adx(&candles, 14);
    assert!(last_some(&a.adx).unwrap() > 20.0);
    assert!(last_some(&a.plus_di).unwrap() > last_some(&a.minus_di).unwrap());
    // 每根 TR = max(2, ...) = 2.5（high-low=2, high-prevclose=1.5... 實際 high=c+1, prev close=c-0.5 → 1.5）→ TR=2
    approx(last_some(&atr(&candles, 14)), 2.0);
    let o = obv(&candles);
    assert!(last_some(&o).unwrap() > 0.0);
}

#[test]
fn heikin_ashi_hand_calc() {
    let candles = vec![
        candle(0, 10.0, 14.0, 9.0, 12.0, 1.0),
        candle(1, 12.0, 16.0, 11.0, 15.0, 1.0),
    ];
    let ha = heikin_ashi(&candles);
    approx(Some(ha[0].close), 11.25);
    approx(Some(ha[0].open), 11.0);
    approx(Some(ha[1].close), 13.5);
    approx(Some(ha[1].open), (11.0 + 11.25) / 2.0);
    approx(Some(ha[1].high), 16.0);
    approx(Some(ha[1].low), 11.0);
}

#[test]
fn aggregate_4h_buckets() {
    // 8 根 60 分 → 2 根 4 小時
    let candles: Vec<Candle> = (0..8)
        .map(|i| {
            candle(
                i * 3600,
                100.0 + i as f64,
                105.0 + i as f64,
                95.0 + i as f64,
                101.0 + i as f64,
                10.0,
            )
        })
        .collect();
    let agg = aggregate(&candles, 4 * 3600);
    assert_eq!(agg.len(), 2);
    approx(Some(agg[0].open), 100.0);
    approx(Some(agg[0].high), 108.0);
    approx(Some(agg[0].low), 95.0);
    approx(Some(agg[0].close), 104.0);
    approx(agg[0].volume, 40.0);
    assert_eq!(agg[1].time, 4 * 3600);
}

/// TradingView AXP 技術分析頁（2026-12-29）實際樞軸表：
/// 日線面板基準 2026-11（O323.05 H343.89 L300.90 C315.85），12 月開盤 317.44。
#[test]
fn pivot_points_match_tradingview_axp_page() {
    let sets = pivot_points(&candle(0, 323.05, 343.89, 300.90, 315.85, 1.0), 317.44);
    let near = |a: Option<f64>, b: f64| {
        let a = a.unwrap();
        assert!((a - b).abs() < 0.02, "{a} vs {b}");
    };
    let expect = [
        (
            "Classic",
            320.21,
            [339.52, 363.20, 406.18],
            [296.54, 277.23, 234.24],
        ),
        (
            "Fibonacci",
            320.21,
            [336.63, 346.78, 363.20],
            [303.79, 293.65, 277.23],
        ),
        (
            "Camarilla",
            320.21,
            [319.79, 323.73, 327.67],
            [311.91, 307.97, 304.03],
        ),
        (
            "Woodie",
            319.92,
            [338.93, 362.90, 381.92],
            [295.95, 276.93, 252.96],
        ),
    ];
    for (set, (name, p, r, s)) in sets.iter().zip(expect) {
        assert_eq!(set.name, name);
        near(Some(set.p), p);
        near(set.r1, r[0]);
        near(set.r2, r[1]);
        near(set.r3, r[2]);
        near(set.s1, s[0]);
        near(set.s2, s[1]);
        near(set.s3, s[2]);
    }
    let dm = &sets[4];
    assert_eq!(dm.name, "DM");
    near(Some(dm.p), 315.38);
    near(dm.r1, 329.87);
    near(dm.s1, 286.88);
    assert!(dm.r2.is_none() && dm.r3.is_none() && dm.s2.is_none() && dm.s3.is_none());
    // 負值支撐不顯示
    let wide = pivot_points(&candle(0, 100.0, 200.0, 10.0, 100.0, 1.0), 100.0);
    assert!(wide[0].s3.is_none());
}

#[test]
fn rating_labels_and_counts() {
    assert_eq!(label_for(-0.6), "強力賣出");
    assert_eq!(label_for(-0.3), "賣出");
    assert_eq!(label_for(0.0), "中立");
    assert_eq!(label_for(0.3), "買入");
    assert_eq!(label_for(0.6), "強力買入");

    // 強勢上漲 300 根：均線應多數買入，RSI7/14 有值
    let closes: Vec<f64> = (0..300).map(|i| 50.0 + i as f64 * 0.4).collect();
    let candles = series_candles(&closes);
    let r = technical_rating(&candles);
    assert_eq!(r.oscillator_rows.len(), 11);
    assert_eq!(r.ma_rows.len(), 15);
    assert_eq!(r.pivots.len(), 5);
    assert!(r.moving_averages.buy >= 13, "buy={}", r.moving_averages.buy);
    assert!(r.summary.score.unwrap() > 0.1);
}

#[test]
fn rating_insufficient_data_excluded() {
    let candles = series_candles(&[100.0, 101.0, 102.0]);
    let r = technical_rating(&candles);
    // 資料不足的列不得假裝中立
    assert!(r.ma_rows.iter().any(|row| row.vote == Vote::Insufficient));
    assert_eq!(
        r.moving_averages.buy + r.moving_averages.neutral + r.moving_averages.sell,
        0
    );
}

#[test]
fn oscillator_extras_ranges() {
    let closes: Vec<f64> = (0..120)
        .map(|i| 100.0 + (i as f64 * 0.4).sin() * 12.0 + i as f64 * 0.1)
        .collect();
    let candles = series_candles(&closes);
    assert!(last_some(&awesome_oscillator(&candles)).is_some());
    approx(last_some(&momentum(&closes, 10)), closes[119] - closes[109]);
    let sr = stoch_rsi(&closes, 14, 14, 3, 3);
    let k = last_some(&sr.k).unwrap();
    assert!((0.0..=100.0).contains(&k));
    assert!(last_some(&bull_bear_power(&candles, 13)).is_some());
    let u = last_some(&ultimate_oscillator(&candles)).unwrap();
    assert!((0.0..=100.0).contains(&u));
    assert!(last_some(&vwma(&candles, 20)).is_some());
    assert!(last_some(&hull_ma(&closes, 9)).is_some());
    assert!(last_some(&ichimoku_base(&candles, 26)).is_some());
}

#[test]
fn bundle_rsi_pane_has_two_lines() {
    let closes: Vec<f64> = (0..100)
        .map(|i| 100.0 + (i as f64 * 0.6).sin() * 5.0)
        .collect();
    let candles = series_candles(&closes);
    let bundle = build_bundle(&candles, &IndicatorSettings::default(), "1d");
    let rsi_pane = bundle
        .panes
        .iter()
        .find(|p| p.name == "RSI")
        .expect("RSI pane");
    assert_eq!(rsi_pane.lines.len(), 2);
    assert_eq!(rsi_pane.lines[0].name, "RSI7");
    assert_eq!(rsi_pane.lines[1].name, "RSI14");
    assert_eq!(rsi_pane.guides, vec![30.0, 50.0, 70.0]);
}

#[test]
fn parse_chart_filters_nulls() {
    let value: serde_json::Value = serde_json::json!({
        "chart": {"result": [{
            "meta": {"symbol": "NVDA", "longName": "NVIDIA Corporation", "exchangeName": "NMS",
                     "fullExchangeName": "NasdaqGS", "currency": "USD", "regularMarketPrice": 141.44,
                     "fiftyTwoWeekHigh": 243.37, "fiftyTwoWeekLow": 118.25, "gmtoffset": -18000},
            "timestamp": [1000, 2000, 3000],
            "indicators": {"quote": [{
                "open": [10.0, null, 12.0], "high": [11.0, null, 13.0],
                "low": [9.0, null, 11.0], "close": [10.5, null, 12.5],
                "volume": [100.0, null, 200.0]
            }]}
        }]}
    });
    let data = parse_chart(&value, "1d").unwrap();
    assert_eq!(data.candles.len(), 2);
    assert_eq!(data.dropped_null_candles, 1, "null K 線計數明示");
    assert_eq!(data.meta.symbol, "NVDA");
    approx(data.meta.week52_high, 243.37);
}

#[test]
fn parse_spark_missing_symbol_marked() {
    let value: serde_json::Value = serde_json::json!({
        "spark": {"result": [{
            "symbol": "CSCO",
            "response": [{"meta": {"symbol": "CSCO", "regularMarketPrice": 131.5,
                "chartPreviousClose": 130.97, "regularMarketVolume": 32688504.0}}]
        }]}
    });
    let quotes = parse_spark(&value, &["CSCO".into(), "ZZZZZZ".into()]);
    assert_eq!(quotes.len(), 2);
    approx(quotes[0].change, 0.53);
    assert!(quotes[1].error.is_some());
    assert!(quotes[1].price.is_none());
}

#[test]
fn parse_search_filters_foreign_and_futures() {
    let value: serde_json::Value = serde_json::json!({
        "quotes": [
            {"symbol": "^VIX", "shortname": "CBOE Volatility Index", "exchange": "CXI", "quoteType": "INDEX"},
            {"symbol": "NVDA.TO", "shortname": "NVIDIA CDR", "exchange": "TOR", "quoteType": "EQUITY"},
            {"symbol": "SAAPL=F", "shortname": "Apple Futures", "exchange": "CME", "quoteType": "FUTURE"},
            {"symbol": "AAPL", "shortname": "Apple Inc.", "exchange": "NMS", "quoteType": "EQUITY"}
        ]
    });
    let hits = parse_search(&value);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].symbol, "^VIX");
    assert_eq!(normalize_symbol("vix"), "^VIX");
    assert_eq!(normalize_symbol(" nvda "), "NVDA");
    assert_eq!(normalize_symbol("brk.b"), "BRK-B");
    assert_eq!(normalize_symbol("SHOP.TO"), "SHOP.TO");
}

#[test]
fn db_seed_and_crud() {
    let db = Db::open_in_memory().unwrap();
    let list = db.watchlist().unwrap();
    assert_eq!(list, crate::db::SEED_WATCHLIST);
    let list = db.watchlist_add("AXP").unwrap();
    assert_eq!(list.last().unwrap(), "AXP");
    let list = db.watchlist_remove("AXP").unwrap();
    assert_eq!(list, crate::db::SEED_WATCHLIST);

    let d = db
        .drawing_add(
            "NVDA",
            "trendline",
            "[{\"time\":1,\"price\":10}]",
            "#2962ff",
        )
        .unwrap();
    assert_eq!(db.drawings("NVDA").unwrap().len(), 1);
    db.drawing_delete(d.id).unwrap();
    assert_eq!(db.drawings("NVDA").unwrap().len(), 0);

    let a = db.alert_add("NVDA", "above", 200.0, 1000).unwrap();
    db.alert_trigger(a.id, 2000).unwrap();
    let alerts = db.alerts().unwrap();
    assert!(!alerts[0].active);
    assert_eq!(alerts[0].triggered_at, Some(2000));

    db.layout_save("我的版面", "{\"layout\":2}").unwrap();
    assert_eq!(db.layout_list().unwrap(), vec!["我的版面".to_string()]);
    assert!(db.layout_load("我的版面").unwrap().is_some());

    db.set_setting("theme", "dark").unwrap();
    assert_eq!(db.get_setting("theme").unwrap().as_deref(), Some("dark"));
}

/// 美東當地時間 → unix（測試建構用）
fn et_unix(y: i64, m: u32, d: u32, hh: i64, mm: i64) -> i64 {
    eastern::eastern_to_unix(eastern::days_from_civil(y, m, d), hh * 3600 + mm * 60)
}

#[test]
fn eastern_dst_transitions_2026() {
    // 2026 DST：3/8（第二個週日）02:00 EST→EDT，11/1（第一個週日）02:00 EDT→EST
    let before_spring = et_unix(2026, 3, 8, 1, 59);
    let et = eastern::to_eastern(before_spring);
    assert_eq!(
        (et.hour, et.minute, et.offset),
        (1, 59, eastern::EST_OFFSET)
    );
    let after_spring = before_spring + 60; // UTC 07:00，當地跳到 03:00 EDT
    let et = eastern::to_eastern(after_spring);
    assert_eq!((et.hour, et.minute, et.offset), (3, 0, eastern::EDT_OFFSET));
    assert_eq!(et.date_string(), "2026-03-08");
    assert_eq!(et.weekday, 0); // 週日

    let before_fall = et_unix(2026, 11, 1, 1, 59); // 第一次 01:59（EDT）
    let et = eastern::to_eastern(before_fall);
    assert_eq!(
        (et.hour, et.minute, et.offset),
        (1, 59, eastern::EDT_OFFSET)
    );
    let after_fall = before_fall + 60; // 回撥到 01:00 EST
    let et = eastern::to_eastern(after_fall);
    assert_eq!((et.hour, et.minute, et.offset), (1, 0, eastern::EST_OFFSET));

    // 冬/夏偏移與日期字串
    assert_eq!(eastern::offset_at(et_unix(2026, 1, 5, 12, 0)), -5 * 3600);
    assert_eq!(eastern::offset_at(et_unix(2026, 7, 6, 12, 0)), -4 * 3600);
    assert_eq!(
        eastern::eastern_date_string(et_unix(2026, 12, 22, 9, 30)),
        "2026-12-22"
    );
    // 往返一致（冬/夏）
    for (y, m, d) in [(2026, 1, 5), (2026, 7, 6), (2026, 12, 22)] {
        let t = et_unix(y, m, d, 9, 30);
        let et = eastern::to_eastern(t);
        assert_eq!(
            (et.year, et.month, et.day, et.hour, et.minute),
            (y, m, d, 9, 30)
        );
    }
}

#[test]
fn aggregate_4h_eastern_winter_summer_prepost_excluded() {
    // 一天 60m 根：盤前 08:30、正規盤 09:30..15:30、盤後 16:00/17:00
    let day = |y: i64, m: u32, d: u32| -> Vec<Candle> {
        [
            (8, 30),
            (9, 30),
            (10, 30),
            (11, 30),
            (12, 30),
            (13, 30),
            (14, 30),
            (15, 30),
            (16, 0),
            (17, 0),
        ]
        .iter()
        .enumerate()
        .map(|(i, (hh, mm))| {
            candle(
                et_unix(y, m, d, *hh, *mm),
                100.0 + i as f64,
                105.0 + i as f64,
                95.0 + i as f64,
                101.0 + i as f64,
                10.0,
            )
        })
        .collect()
    };
    // 冬令 2026-01-05（週一 EST）：桶起點 09:30 ET = 14:30 UTC，13:30 ET = 18:30 UTC
    let agg = aggregate_4h_eastern(&day(2026, 1, 5));
    assert_eq!(agg.len(), 2, "盤前盤後根不入桶");
    assert_eq!(agg[0].time, et_unix(2026, 1, 5, 9, 30));
    assert_eq!(agg[0].time % 86_400, 14 * 3600 + 30 * 60);
    assert_eq!(agg[1].time, et_unix(2026, 1, 5, 13, 30));
    approx(Some(agg[0].open), 101.0); // 09:30 根（i=1），盤前根 i=0 不入
    approx(Some(agg[0].close), 105.0); // 12:30 根（i=4）
    approx(agg[0].volume, 40.0);
    approx(Some(agg[1].close), 108.0); // 15:30 根（i=7），16:00 盤後不入
    approx(agg[1].volume, 30.0);

    // 夏令 2026-07-06（週一 EDT）：桶起點 09:30 ET = 13:30 UTC
    let agg = aggregate_4h_eastern(&day(2026, 7, 6));
    assert_eq!(agg.len(), 2);
    assert_eq!(agg[0].time % 86_400, 13 * 3600 + 30 * 60);
    assert_eq!(agg[1].time, et_unix(2026, 7, 6, 13, 30));

    // 跨 DST 歷史：2026-03-06（週五 EST）桶 14:30 UTC，03-09（週一 EDT）桶 13:30 UTC
    let mut both = day(2026, 3, 6);
    both.extend(day(2026, 3, 9));
    let agg = aggregate_4h_eastern(&both);
    assert_eq!(agg.len(), 4);
    assert_eq!(agg[0].time % 86_400, 14 * 3600 + 30 * 60);
    assert_eq!(agg[2].time % 86_400, 13 * 3600 + 30 * 60);
}

#[test]
fn vwap_eastern_day_reset_across_dst() {
    // 2026-03-08 DST 開始。03-08 23:30 EDT 與 03-09 00:30 EDT 是不同美東日，
    // 固定 gmtoffset=-5 會把後者誤判為 03-08 23:30 而不重置。
    let candles = vec![
        candle(et_unix(2026, 3, 8, 23, 30), 10.0, 12.0, 9.0, 12.0, 100.0), // tp=11
        candle(et_unix(2026, 3, 9, 0, 30), 20.0, 21.0, 18.0, 21.0, 50.0),  // tp=20
        candle(et_unix(2026, 3, 9, 9, 30), 20.0, 24.0, 21.0, 24.0, 50.0),  // tp=23
    ];
    let v = vwap(&candles);
    approx(v[0], 11.0);
    approx(v[1], 20.0); // 新美東日重置
    approx(v[2], (20.0 * 50.0 + 23.0 * 50.0) / 100.0);
}

#[test]
fn bundle_vwap_disabled_on_daily_with_warning() {
    let closes: Vec<f64> = (0..60).map(|i| 100.0 + i as f64).collect();
    let candles = series_candles(&closes);
    let mut settings = IndicatorSettings {
        vwap: true,
        ..Default::default()
    };
    let daily = build_bundle(&candles, &settings, "1d");
    assert!(!daily.overlay.iter().any(|l| l.name == "VWAP"));
    assert_eq!(
        daily.warnings,
        vec!["VWAP 僅適用分鐘/小時週期，日線以上已停用".to_string()]
    );
    let intraday = build_bundle(&candles, &settings, "30m");
    assert!(intraday.overlay.iter().any(|l| l.name == "VWAP"));
    assert!(intraday.warnings.is_empty());
    settings.vwap = false;
    let off = build_bundle(&candles, &settings, "1wk");
    assert!(off.warnings.is_empty(), "VWAP 未開啟不應警告");
}

#[test]
fn gauge_insufficient_score_none_summary_averages_valid_only() {
    // 8 根：均線與震盪全資料不足（v0.1.4 短資料守衛，MACD/BBP 不再投票）
    let candles = series_candles(&[100.0, 101.0, 102.0, 101.0, 103.0, 104.0, 103.0, 105.0]);
    let r = technical_rating(&candles);
    assert_eq!(r.moving_averages.score, None);
    assert_eq!(r.moving_averages.label, "資料不足");
    assert_eq!(r.oscillators.score, None);
    assert_eq!(r.oscillators.label, "資料不足");
    assert_eq!(r.summary.score, None);
    assert!(r
        .oscillator_rows
        .iter()
        .all(|x| x.vote == Vote::Insufficient && x.value.is_none()));

    // 空資料：三儀表全資料不足，不假裝中立
    let r = technical_rating(&[]);
    for g in [&r.oscillators, &r.moving_averages, &r.summary] {
        assert_eq!(g.score, None);
        assert_eq!(g.label, "資料不足");
    }
}

#[test]
fn oscillator_missing_prev_or_pair_is_insufficient_not_neutral() {
    // 15 根：RSI14 只有一個值、無前值 → 資料不足（舊版判中立）
    let closes: Vec<f64> = (0..15)
        .map(|i| 100.0 + (i as f64 * 0.9).sin() * 5.0)
        .collect();
    let r = technical_rating(&series_candles(&closes));
    let rsi_row = r
        .oscillator_rows
        .iter()
        .find(|x| x.name == "RSI (14)")
        .unwrap();
    assert_eq!(rsi_row.value, None, "未達最少根數不顯示假值");
    assert_eq!(rsi_row.vote, Vote::Insufficient);

    // 16 根：Stochastic %K 有值、%D 尚無 → 資料不足
    let closes: Vec<f64> = (0..16)
        .map(|i| 100.0 + (i as f64 * 0.9).sin() * 5.0)
        .collect();
    let r = technical_rating(&series_candles(&closes));
    let st_row = r
        .oscillator_rows
        .iter()
        .find(|x| x.name.starts_with("Stochastic %K"))
        .unwrap();
    assert_eq!(st_row.value, None, "未達 18 根不顯示假值");
    assert_eq!(st_row.vote, Vote::Insufficient);
}

#[test]
fn ma_rows_require_period_candles() {
    // 50 根：EMA/SMA 100、200 資料不足且 value 為 None；EMA50 有值計票
    let closes: Vec<f64> = (0..50).map(|i| 100.0 + i as f64).collect();
    let r = technical_rating(&series_candles(&closes));
    for name in ["EMA (100)", "EMA (200)", "SMA (100)", "SMA (200)"] {
        let row = r.ma_rows.iter().find(|x| x.name == name).unwrap();
        assert_eq!(row.vote, Vote::Insufficient, "{name}");
        assert_eq!(row.value, None, "{name} 不應顯示假值");
    }
    let ema50 = r.ma_rows.iter().find(|x| x.name == "EMA (50)").unwrap();
    assert!(ema50.value.is_some());
    assert_ne!(ema50.vote, Vote::Insufficient);
}

/// 期別：1/5/15 分用前一日、30 分～4 小時用前一週、日線用前一月、週/月線用前一年
#[test]
fn pivot_basis_period_follows_tradingview() {
    let day = |m: u32, d: u32, base: f64| {
        candle(
            et_unix(2026, m, d, 9, 30),
            base,
            base + 10.0,
            base - 10.0,
            base,
            1.0,
        )
    };
    // 週四 12-17、週五 12-18、週一 12-21、週二 12-22
    let daily = vec![
        day(12, 17, 100.0),
        day(12, 18, 200.0),
        day(12, 21, 300.0),
        day(12, 22, 400.0),
    ];
    let intraday = vec![candle(
        et_unix(2026, 12, 22, 10, 0),
        400.0,
        405.0,
        398.0,
        402.0,
        1.0,
    )];

    let r = technical_rating_for(&intraday, "15m", Some(&daily));
    assert_eq!(r.pivot_basis_time, Some(et_unix(2026, 12, 21, 9, 30)));
    approx(Some(r.pivots[0].p), 300.0);
    // Woodie 用本日開盤 400：(310+290+2*400)/4
    approx(Some(r.pivots[3].p), 350.0);

    for interval in ["30m", "60m", "4h"] {
        let r = technical_rating_for(&intraday, interval, Some(&daily));
        assert_eq!(
            r.pivot_basis_time,
            Some(et_unix(2026, 12, 17, 9, 30)),
            "{interval}"
        );
        // 前一週 H=210 L=90 C=200
        approx(Some(r.pivots[0].p), 500.0 / 3.0);
        assert!(r.pivot_note.contains("前一週"));
    }

    // 日線抓取失敗：不以盤中資料冒充
    let r = technical_rating_for(&intraday, "15m", Some(&[]));
    assert!(r.pivots.is_empty() && r.pivot_basis_time.is_none());
    assert!(r.pivot_note.contains("資料不足"));

    // 未提供日線：由盤中資料聚合，只用最後一根之前的日子（回放不看未來）
    let bars = vec![
        candle(
            et_unix(2026, 12, 18, 10, 0),
            195.0,
            210.0,
            190.0,
            200.0,
            1.0,
        ),
        candle(
            et_unix(2026, 12, 18, 15, 30),
            200.0,
            215.0,
            198.0,
            202.0,
            1.0,
        ),
        candle(
            et_unix(2026, 12, 21, 10, 0),
            295.0,
            310.0,
            290.0,
            300.0,
            1.0,
        ),
    ];
    let r = technical_rating_for(&bars, "15m", None);
    approx(Some(r.pivots[0].p), (215.0 + 190.0 + 202.0) / 3.0);

    // 日線：前一月整月聚合
    let two_months = vec![
        day(11, 2, 100.0),
        day(11, 30, 200.0),
        day(12, 1, 300.0),
        day(12, 22, 400.0),
    ];
    let r = technical_rating_for(&two_months, "1d", None);
    approx(Some(r.pivots[0].p), (210.0 + 90.0 + 200.0) / 3.0);
    approx(Some(r.pivots[3].p), (210.0 + 90.0 + 600.0) / 4.0);

    // 週/月線：前一年
    let years = vec![
        candle(et_unix(2025, 3, 3, 0, 0), 95.0, 110.0, 90.0, 100.0, 1.0),
        candle(et_unix(2025, 12, 1, 0, 0), 95.0, 130.0, 95.0, 120.0, 1.0),
        candle(et_unix(2026, 1, 1, 0, 0), 125.0, 140.0, 120.0, 130.0, 1.0),
    ];
    for interval in ["1wk", "1mo"] {
        let r = technical_rating_for(&years, interval, None);
        approx(Some(r.pivots[0].p), (130.0 + 90.0 + 120.0) / 3.0);
    }
    let r = technical_rating_for(&years[2..], "1mo", None);
    assert!(r.pivots.is_empty());
}

/// Yahoo 尾端即時報價根：月線併入當月、收盤零量根移除（2026-12-28 實際回應形狀）
#[test]
fn fold_live_quote_removes_phantom_bars() {
    // 月線：12 月根 + 當日報價根 → 一根
    let mut m = vec![
        candle(
            et_unix(2026, 11, 1, 0, 0),
            323.0,
            343.9,
            300.9,
            315.85,
            57.0,
        ),
        candle(
            et_unix(2026, 12, 1, 0, 0),
            317.4,
            322.0,
            286.0,
            306.66,
            53.0,
        ),
        candle(
            et_unix(2026, 12, 28, 16, 0) + 38,
            305.6,
            325.0,
            304.7,
            306.86,
            2.0,
        ),
    ];
    fold_live_quote(&mut m, "1mo", false);
    assert_eq!(m.len(), 2);
    assert_eq!(m[1].time, et_unix(2026, 12, 1, 0, 0));
    approx(Some(m[1].open), 317.4);
    approx(Some(m[1].high), 325.0);
    approx(Some(m[1].low), 286.0);
    approx(Some(m[1].close), 306.86);
    approx(m[1].volume, 55.0);

    // ^VIX 報價根 open=0：0 不得變成最低價
    let mut v = vec![
        candle(et_unix(2026, 12, 1, 1, 0), 21.4, 27.9, 14.7, 14.8, 0.0),
        candle(et_unix(2026, 12, 28, 16, 15), 0.0, 15.4, 15.4, 15.4, 0.0),
    ];
    fold_live_quote(&mut v, "1mo", false);
    assert_eq!(v.len(), 1);
    approx(Some(v[0].low), 14.7);

    // 30 分：16:00 零量四價相同 → 移除；15:30 真 K 線保留
    let real = candle(
        et_unix(2026, 12, 28, 15, 30),
        306.9,
        307.1,
        306.3,
        306.86,
        226690.0,
    );
    let stub = candle(
        et_unix(2026, 12, 28, 16, 0),
        306.86,
        306.86,
        306.86,
        306.86,
        0.0,
    );
    let mut c = vec![real, stub];
    fold_live_quote(&mut c, "30m", false);
    assert_eq!(c, vec![real]);
    // 60 分：16:00 落在 15:30 那根內，併入
    let mut c = vec![real, stub];
    fold_live_quote(&mut c, "60m", false);
    assert_eq!(c, vec![real]);
    // 盤前盤後開啟時 16:00 是合法時段；盤中零量根也不動
    let mut c = vec![real, stub];
    fold_live_quote(&mut c, "30m", true);
    assert_eq!(c.len(), 2);
    let noon = candle(
        et_unix(2026, 12, 28, 12, 0),
        300.0,
        300.0,
        300.0,
        300.0,
        0.0,
    );
    let mut c = vec![
        candle(
            et_unix(2026, 12, 28, 11, 30),
            300.0,
            301.0,
            299.0,
            300.0,
            5.0,
        ),
        noon,
    ];
    fold_live_quote(&mut c, "30m", false);
    assert_eq!(c.len(), 2);
}

/// 月線不得用 range=max（Yahoo 會降成季線）
#[test]
fn monthly_url_uses_explicit_period() {
    let (iv, range) = interval_range("1mo").unwrap();
    let url = crate::yahoo::chart_url("AXP", iv, range, false, 1_798_532_872);
    assert!(url.contains("period1=0&period2=1798532872") && url.contains("interval=1mo"));
    assert!(!url.contains("range="));
    assert!(crate::yahoo::chart_url("AXP", "1d", "5y", false, 1).contains("range=5y"));
}

/// 官方規則：強勢趨勢末端 Ultimate Oscillator >70 為買入（舊版判反）
#[test]
fn ultimate_oscillator_vote_direction() {
    let up: Vec<Candle> = (0..80)
        .map(|i| {
            let p = 100.0 + i as f64;
            candle(i * 86_400, p, p + 1.0, p, p + 1.0, 1.0)
        })
        .collect();
    let r = technical_rating(&up);
    let row = r
        .oscillator_rows
        .iter()
        .find(|x| x.name.starts_with("Ultimate"))
        .unwrap();
    assert!(row.value.unwrap() > 70.0);
    assert_eq!(row.vote, Vote::Buy);
}

#[test]
fn db_watchlist_seed_once_delete_all_reopen_stays_empty() {
    let path = std::env::temp_dir().join(format!(
        "rustview-test-seed-{}-{}.db",
        std::process::id(),
        "once"
    ));
    let cleanup = |p: &std::path::Path| {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", p.display()));
        }
    };
    cleanup(&path);
    {
        let db = Db::open(&path).unwrap();
        assert_eq!(db.watchlist().unwrap(), crate::db::SEED_WATCHLIST);
        for s in db.watchlist().unwrap() {
            db.watchlist_remove(&s).unwrap();
        }
        assert!(db.watchlist().unwrap().is_empty());
    }
    {
        let db = Db::open(&path).unwrap();
        assert!(
            db.watchlist().unwrap().is_empty(),
            "刪光重啟不得復活種子名單"
        );
    }
    cleanup(&path);
}

#[test]
fn db_existing_watchlist_without_flag_not_reseeded() {
    // 既有 DB（watchlist 非空、無旗標）：只補旗標，不重種
    let path = std::env::temp_dir().join(format!(
        "rustview-test-seed-{}-{}.db",
        std::process::id(),
        "legacy"
    ));
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    {
        let db = Db::open(&path).unwrap();
        for s in db.watchlist().unwrap() {
            if !["NVDA", "AAPL", "SPY"].contains(&s.as_str()) {
                db.watchlist_remove(&s).unwrap();
            }
        }
        db.0.execute("DELETE FROM settings WHERE key='watchlist_seeded'", [])
            .unwrap();
    }
    {
        let db = Db::open(&path).unwrap();
        assert_eq!(db.watchlist().unwrap().len(), 3, "既有名單不重種");
        assert_eq!(
            db.get_setting("watchlist_seeded").unwrap().as_deref(),
            Some("1"),
            "補上旗標"
        );
    }
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

#[test]
fn db_validation_alert_and_watchlist() {
    let db = Db::open_in_memory().unwrap();
    for bad_price in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(
            db.alert_add("NVDA", "above", bad_price, 1000).is_err(),
            "價格 {bad_price} 應拒絕"
        );
    }
    assert!(db.alert_add("NVDA", "up", 200.0, 1000).is_err());
    assert!(db.alert_add("NVDA", "", 200.0, 1000).is_err());
    assert!(db.alert_add("NVDA", "below", 200.0, 1000).is_ok());

    for bad in ["", "NV DA", "NVDA!", "A".repeat(21).as_str()] {
        assert!(db.watchlist_add(bad).is_err(), "代號 {bad:?} 應拒絕");
    }
    // add/remove 正規化一致：頭尾空白與小寫視為同一代號
    assert!(db
        .watchlist_add(" axp ")
        .unwrap()
        .contains(&"AXP".to_string()));
    assert!(!db
        .watchlist_remove("axp")
        .unwrap()
        .contains(&"AXP".to_string()));
    assert!(db.watchlist_add("BRK.B").is_ok());
    assert!(db.watchlist_add("^VIX").is_ok());
    assert!(db.watchlist_add("BRK-B").is_ok());
}

#[test]
fn parse_spark_duplicate_symbols_both_reported() {
    let value: serde_json::Value = serde_json::json!({
        "spark": {"result": [{
            "symbol": "CSCO",
            "response": [{"meta": {"symbol": "CSCO", "regularMarketPrice": 131.5,
                "chartPreviousClose": 130.97, "fulldayPrice": 131.29}}]
        }]}
    });
    let quotes = parse_spark(&value, &["CSCO".into(), "CSCO".into()]);
    assert_eq!(quotes.len(), 2);
    approx(quotes[0].price, 131.5);
    approx(quotes[1].price, 131.5);
    assert!(quotes[1].error.is_none(), "重複代號第二筆也應有報價");
    // fulldayPrice → extended_price；無 pre/post 欄位 → None（不假造）
    approx(quotes[0].extended_price, 131.29);
    assert_eq!(quotes[0].extended_price_time, None, "來源無成交時間不假造");
    assert_eq!(quotes[0].pre_price, None);
    assert_eq!(quotes[0].post_price, None);
}

#[test]
fn parse_search_index_iex_class_share_and_foreign_suffix() {
    let value: serde_json::Value = serde_json::json!({
        "quotes": [
            {"symbol": "^XYZIDX", "shortname": "Some Index", "exchange": "XYZ", "quoteType": "INDEX"},
            {"symbol": "IEXL", "shortname": "IEX Listed", "exchange": "IEX", "quoteType": "EQUITY"},
            {"symbol": "BRK.B", "shortname": "Berkshire B", "exchange": "NYQ", "quoteType": "EQUITY"},
            {"symbol": "SHOP.TO", "shortname": "Shopify Toronto", "exchange": "TOR", "quoteType": "EQUITY"},
            {"symbol": "NVDA.TO", "shortname": "NVIDIA CDR", "exchange": "NMS", "quoteType": "EQUITY"},
            {"symbol": "SAP.DE", "shortname": "SAP XETRA", "exchange": "GER", "quoteType": "EQUITY"},
            {"symbol": "AAA", "shortname": "Nasdaq alias", "exchange": "NAS", "quoteType": "EQUITY"},
            {"symbol": "BBB", "shortname": "NYSE alias", "exchange": "NYS", "quoteType": "EQUITY"},
            {"symbol": "CCC", "shortname": "AMEX alias", "exchange": "AMX", "quoteType": "ETF"},
            {"symbol": "DDD", "shortname": "Arca alias", "exchange": "ARCX", "quoteType": "ETF"},
            {"symbol": "EEE", "shortname": "Nasdaq MIC", "exchange": "XNAS", "quoteType": "EQUITY"},
            {"symbol": "FFF", "shortname": "NYSE MIC", "exchange": "XNYS", "quoteType": "EQUITY"}
        ]
    });
    let hits = parse_search(&value);
    let symbols: Vec<&str> = hits.iter().map(|h| h.symbol.as_str()).collect();
    assert_eq!(
        symbols,
        vec!["^XYZIDX", "IEXL", "BRK.B", "AAA", "BBB", "CCC", "DDD", "EEE", "FFF"]
    );
}

/* ---------- v0.1.1 logo 選取（合成回傳） ---------- */
use crate::logo::{encode_base64, parse_symbol_search, select_logoid, strip_tags, validate_svg};

fn logo_candidates(json: &str) -> Vec<crate::logo::LogoCandidate> {
    parse_symbol_search(&serde_json::from_str(json).unwrap())
}

#[test]
fn logo_select_exact_symbol_us_exchange_only() {
    // ANT：CSE 的 anteros-metals 不可選，須選 NASDAQ 的 anthropic
    let cands = logo_candidates(
        r#"{"symbols":[
          {"symbol":"<em>ANT</em>","exchange":"CSE","type":"stock","logoid":"anteros-metals"},
          {"symbol":"<em>ANT</em>","exchange":"NASDAQ","type":"stock","logoid":"anthropic"},
          {"symbol":"ANTA","exchange":"NASDAQ","type":"stock","logoid":"anta"},
          {"symbol":"<em>ANT</em>","exchange":"NASDAQ","type":"crypto","logoid":"ant-coin"}
        ]}"#,
    );
    assert_eq!(select_logoid("ANT", &cands).as_deref(), Some("anthropic"));
}

#[test]
fn logo_select_em_tags_null_logoid_and_missing() {
    assert_eq!(strip_tags("<em>NV</em>DA"), "NVDA");
    // logoid null / 空字串 / 非法字元一律視為無 logo，不貼錯
    let cands = logo_candidates(
        r#"{"symbols":[
          {"symbol":"<em>NVDA</em>","exchange":"NASDAQ","type":"stock","logoid":null},
          {"symbol":"<em>NVDA</em>","exchange":"NYSE","type":"stock","logoid":""},
          {"symbol":"<em>NVDA</em>","exchange":"AMEX","type":"stock","logoid":"../evil"}
        ]}"#,
    );
    assert_eq!(select_logoid("NVDA", &cands), None);
    // 查無 / 空回應
    assert_eq!(
        select_logoid("ZZZZZZ", &logo_candidates(r#"{"symbols":[]}"#)),
        None
    );
    assert_eq!(select_logoid("ZZZZZZ", &logo_candidates(r#"{}"#)), None);
    // 只有非美股交易所 -> None（fallback 首字母，不貼外國同名公司）
    let foreign = logo_candidates(
        r#"{"symbols":[{"symbol":"<em>SHOP</em>","exchange":"TSX","type":"stock","logoid":"shopify"}]}"#,
    );
    assert_eq!(select_logoid("SHOP", &foreign), None);
}

#[test]
fn logo_select_exchange_and_type_priority_fund_index() {
    // TQQQ 類 fund + ARCA 可選；主要交易所內類型優先於交易所：
    // NYSE stock 勝 NASDAQ fund（不可因交易所優先貼錯 fund logo）
    let cands = logo_candidates(
        r#"{"symbols":[
          {"symbol":"<em>TQQQ</em>","exchange":"ARCA","type":"fund","logoid":"proshares"},
          {"symbol":"<em>XYZ</em>","exchange":"NYSE","type":"fund","logoid":"xyz-fund"},
          {"symbol":"<em>XYZ</em>","exchange":"NYSE","type":"stock","logoid":"xyz-stock"},
          {"symbol":"<em>XYZ</em>","exchange":"NASDAQ","type":"fund","logoid":"xyz-nasdaq-fund"}
        ]}"#,
    );
    assert_eq!(select_logoid("TQQQ", &cands).as_deref(), Some("proshares"));
    assert_eq!(
        select_logoid("XYZ", &cands).as_deref(),
        Some("xyz-stock"),
        "類型優先於交易所：NYSE stock 勝 NASDAQ fund"
    );
    // ^VIX 查詢去 ^ 後比對 VIX index
    let vix = logo_candidates(
        r#"{"symbols":[{"symbol":"<em>VIX</em>","exchange":"CBOE","type":"index","logoid":"vix"}]}"#,
    );
    assert_eq!(select_logoid("^VIX", &vix).as_deref(), Some("vix"));
}

#[test]
fn logo_svg_validation_and_base64() {
    assert!(validate_svg("<svg xmlns='http://www.w3.org/2000/svg'></svg>").is_ok());
    assert!(validate_svg("<?xml version='1.0'?><svg></svg>").is_ok());
    assert!(validate_svg("<html>not svg</html>").is_err());
    assert!(validate_svg("").is_err());
    assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
    assert_eq!(encode_base64(b"a"), "YQ==");
    assert_eq!(encode_base64(b""), "");
}

#[test]
fn db_logo_cache_roundtrip_and_symbol_validation_unified() {
    let db = Db::open_in_memory().unwrap();
    assert!(db.logo_get("NVDA").unwrap().is_none());
    db.logo_put("NVDA", Some("nvidia"), Some("<svg/>"), 1000, None)
        .unwrap();
    let e = db.logo_get("NVDA").unwrap().unwrap();
    assert_eq!(e.logoid.as_deref(), Some("nvidia"));
    assert_eq!(e.svg.as_deref(), Some("<svg/>"));
    db.logo_put("ZZZZZZ", None, None, 2000, Some("查無 logo"))
        .unwrap();
    let miss = db.logo_get("ZZZZZZ").unwrap().unwrap();
    assert!(miss.svg.is_none() && miss.fetched_at == 2000);
    // 前後端一致：= 與超過 15 字元拒絕，alert_add 也驗代號
    assert!(db.watchlist_add("ES=F").is_err());
    assert!(db.alert_add("ES=F", "above", 100.0, 1000).is_err());
    assert!(db.alert_add(&"A".repeat(16), "above", 100.0, 1000).is_err());
    assert!(db.alert_add("BRK.B", "above", 100.0, 1000).is_ok());
    assert!(db.watchlist_add(&"A".repeat(15)).is_ok());
}

#[test]
fn bundle_envelope_and_bollinger_are_bands_with_tv_labels() {
    let candles = series_candles(&(0..150).map(|i| 100.0 + i as f64).collect::<Vec<_>>());
    let mut s = IndicatorSettings::default();
    assert!(s.envelope, "Envelope 預設開啟（100/2.5）");
    s.bollinger = true;
    let b = build_bundle(&candles, &s, "30m");
    assert_eq!(b.bands.len(), 2);
    let env = b.bands.iter().find(|x| x.name == "Env").unwrap();
    assert_eq!(env.label, "Env 100 2.5 close");
    let (mid, upper, lower) = (
        env.mid.last().unwrap().value,
        env.upper.last().unwrap().value,
        env.lower.last().unwrap().value,
    );
    assert!((upper - mid * 1.025).abs() < 1e-9);
    assert!((lower - mid * 0.975).abs() < 1e-9);
    let bb = b.bands.iter().find(|x| x.name == "BB").unwrap();
    assert_eq!(bb.label, "BB 20 2 close");
    // 帶狀指標不再混入泛用 overlay / last_values
    assert!(b
        .overlay
        .iter()
        .all(|l| !l.name.contains("Env") && !l.name.contains("布林")));
    assert!(b
        .last_values
        .iter()
        .all(|(n, _)| !n.contains("Env") && !n.contains("布林")));
    // 參數變更圖例跟著變
    s.envelope_period = 50;
    s.envelope_pct = 3.0;
    let b2 = build_bundle(&candles, &s, "30m");
    assert_eq!(
        b2.bands.iter().find(|x| x.name == "Env").unwrap().label,
        "Env 50 3 close"
    );
}

#[test]
fn clean_extended_zero_volume_indicative_candles() {
    use crate::eastern::{days_from_civil, eastern_to_unix};
    use crate::yahoo::clean_extended_candles;
    let day = days_from_civil(2026, 12, 22); // 週二
    let at = |h: i64, m: i64| eastern_to_unix(day, h * 3600 + m * 60);
    let candles = vec![
        // 前一日正規盤收盤基準
        candle(at(15, 30), 344.0, 346.0, 343.0, 345.0, 1_000_000.0),
        // 實測垃圾根：07:00 零量 H358.04 -> 夾回 open/close
        candle(at(7, 0) + 86_400, 345.2, 358.04, 340.0, 345.5, 0.0),
        // 實測垃圾根：盤後零量 C379.40（偏離前收 >3%）-> 丟棄
        candle(at(17, 0) + 86_400, 346.0, 381.33, 333.63, 379.40, 0.0),
        // 盤前有量根：原樣保留（真實跳空不誤殺）
        candle(at(8, 0) + 86_400, 355.0, 358.04, 354.0, 357.0, 50_000.0),
        // 正規盤零量根：不清洗
        candle(at(10, 0) + 86_400, 357.0, 360.0, 356.0, 359.0, 0.0),
        // 提早收盤日 2026-12-24 14:00 零量垃圾 high -> 夾回（13:00 後算盤外）
        candle(
            eastern_to_unix(days_from_civil(2026, 12, 24), 14 * 3600),
            359.0,
            390.0,
            358.0,
            359.5,
            0.0,
        ),
    ];
    let (out, stats) = clean_extended_candles(&candles);
    assert_eq!(stats.dropped, 1, "C379.40 零量垃圾根應丟棄");
    assert_eq!(stats.clamped, 2, "07:00 與提早收盤日垃圾 high 應夾回");
    assert_eq!(stats.unknown_volume, 0);
    assert_eq!(out.len(), 5);
    assert_eq!(out[1].high, 345.5);
    assert_eq!(out[1].low, 345.2);
    assert_eq!(out[2].high, 358.04, "盤前有量根保留原樣");
    assert_eq!(out[3].high, 360.0, "正規盤零量根不誤殺");
    assert_eq!(out[4].high, 359.5);
    // 清洗後最大單根振幅（相對 close）不再有假影線
    let max_range = out
        .iter()
        .map(|c| (c.high - c.low) / c.close)
        .fold(0.0f64, f64::max);
    assert!(max_range < 0.02, "清洗後振幅應 <2%，實際 {max_range}");
}

#[test]
fn dividend_parse_frequency_trailing_and_estimate() {
    use crate::dividend::{build_dividend_info, parse_dividends};
    let now = 1_800_000_000i64; // 2027-01-15 前後
    let q = 91 * 86_400i64;
    // 季配歷史：最近一筆在 now-30d，金額 0.42
    let history: Vec<(i64, f64)> = (0..8)
        .map(|i| (now - 30 * 86_400 - (7 - i) * q, 0.40 + i as f64 * 0.01))
        .collect();
    let json = serde_json::json!({"chart":{"result":[{"events":{"dividends":
        history.iter().map(|(d,a)| (d.to_string(), serde_json::json!({"amount":a,"date":d})))
            .collect::<serde_json::Map<_,_>>()
    }}]}});
    let parsed = parse_dividends(&json);
    assert_eq!(parsed.len(), 8);
    assert!((parsed.last().unwrap().1 - 0.47).abs() < 1e-9);
    let info = build_dividend_info("CSCO", &parsed, Some(60.0), now, "USD");
    assert!(info.has_dividend);
    assert_eq!(info.frequency, "季配");
    // 近12月：now-365d 內 4 筆（0.44+0.45+0.46+0.47）
    assert!(
        (info.trailing_12m - 1.82).abs() < 1e-9,
        "{}",
        info.trailing_12m
    );
    assert!((info.yield_pct.unwrap() - 1.82 / 60.0 * 100.0).abs() < 1e-9);
    let next = info.next_estimated_date.unwrap();
    assert!(next > now && next <= now + q, "預估下次應在未來一季內");
    assert!(info.payment_date.is_none());
    // 月配
    let monthly: Vec<(i64, f64)> = (0..12)
        .map(|i| (now - (11 - i) * 30 * 86_400, 0.1))
        .collect();
    assert_eq!(
        build_dividend_info("X", &monthly, None, now, "USD").frequency,
        "月配"
    );
    // 無配息：has_dividend=false，與抓取失敗（Err）分開
    let none = build_dividend_info("SHOP", &[], Some(100.0), now, "USD");
    assert!(!none.has_dividend && none.last_date.is_none() && none.trailing_12m == 0.0);
    assert_eq!(
        parse_dividends(&serde_json::json!({"chart":{"result":[{}]}})).len(),
        0
    );
}

#[test]
fn db_multi_watchlist_crud_and_migration() {
    // 舊單清單 DB 遷移：手建舊 schema + 自訂清單（未種過旗標 = 尚未遷移）
    let dir = std::env::temp_dir().join(format!("rustview-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("old.db");
    let _ = std::fs::remove_file(&path);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE watchlist (symbol TEXT PRIMARY KEY, sort INTEGER NOT NULL);
             INSERT INTO watchlist VALUES('AXP',0),('CSCO',1);",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    let lists = db.watchlists().unwrap();
    assert_eq!(lists.len(), 1);
    assert_eq!(lists[0].name, "預設清單");
    assert_eq!(lists[0].symbols, vec!["AXP", "CSCO"], "舊清單遷移不遺失");
    // 新增清單 / 加入 / 重複 / 改名 / 切換獨立保存
    let tech = db.watchlist_create("科技股").unwrap();
    assert!(db.watchlist_create("科技股").is_err(), "重複名稱拒絕");
    db.watchlist_add_to(tech.id, "NVDA").unwrap();
    let after_dup = db.watchlist_add_to(tech.id, "NVDA").unwrap();
    assert_eq!(after_dup, vec!["NVDA"], "重複代號不重複列");
    db.watchlist_add_to(tech.id, "^VIX").unwrap();
    assert_eq!(
        db.watchlist().unwrap(),
        vec!["AXP", "CSCO"],
        "預設清單不受影響"
    );
    db.watchlist_rename(tech.id, "AI 股").unwrap();
    assert_eq!(db.watchlists().unwrap()[1].name, "AI 股");
    // 刪光一份清單代號不復活種子（重開 DB）
    for sym in ["NVDA", "^VIX"] {
        db.watchlist_remove_from(tech.id, sym).unwrap();
    }
    drop(db);
    let db = Db::open(&path).unwrap();
    let lists = db.watchlists().unwrap();
    assert_eq!(lists.len(), 2);
    assert!(lists[1].symbols.is_empty(), "刪光不復活");
    // 刪除整份清單；至少保留一份
    db.watchlist_delete_list(lists[1].id).unwrap();
    assert!(
        db.watchlist_delete_list(lists[0].id).is_err(),
        "最後一份不可刪"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/* ---------- v0.1.1 審查修正輪（後端）回歸測試 ---------- */

#[test]
fn logo_type_priority_and_otc_tier_and_variants() {
    // OTC stock 不蓋主要交易所 fund；主要交易所內 stock 勝 fund（XYZ 見前測）
    let cands = logo_candidates(
        r#"{"symbols":[
          {"symbol":"<em>QQQ</em>","exchange":"OTC","type":"stock","logoid":"qqq-otc-stock"},
          {"symbol":"<em>QQQ</em>","exchange":"NASDAQ","type":"fund","logoid":"invesco"}
        ]}"#,
    );
    assert_eq!(select_logoid("QQQ", &cands).as_deref(), Some("invesco"));
    // BRK.B：點形候選命中；BRK-B（Yahoo 形）亦命中點形；去點/斜線變體命中
    let brk = logo_candidates(
        r#"{"symbols":[{"symbol":"<em>BRK.B</em>","exchange":"NYSE","type":"stock","logoid":"berkshire-hathaway"}]}"#,
    );
    assert_eq!(
        select_logoid("BRK.B", &brk).as_deref(),
        Some("berkshire-hathaway")
    );
    assert_eq!(
        select_logoid("BRK-B", &brk).as_deref(),
        Some("berkshire-hathaway")
    );
    let brkb = logo_candidates(
        r#"{"symbols":[{"symbol":"<em>BRKB</em>","exchange":"NYSE","type":"stock","logoid":"berkshire-b"}]}"#,
    );
    assert_eq!(
        select_logoid("BRK.B", &brkb).as_deref(),
        Some("berkshire-b")
    );
    // ^GSPC -> SPX index 命中；同名外國 SPX 不選
    let spx = logo_candidates(
        r#"{"symbols":[
          {"symbol":"<em>SPX</em>","exchange":"TSX","type":"index","logoid":"spx-ca"},
          {"symbol":"<em>SPX</em>","exchange":"CBOE","type":"index","logoid":"spx-index"}
        ]}"#,
    );
    assert_eq!(select_logoid("^GSPC", &spx).as_deref(), Some("spx-index"));
    // 變體清單形狀
    assert_eq!(
        crate::logo::tv_query_variants("BRK.B"),
        vec!["BRK.B", "BRKB", "BRK/B"]
    );
    assert_eq!(crate::logo::tv_query_variants("^GSPC"), vec!["SPX", "GSPC"]);
    assert_eq!(crate::logo::tv_query_variants("NVDA"), vec!["NVDA"]);
    assert_eq!(crate::logo::tv_query_variants("^VIX"), vec!["VIX"]);
}

#[test]
fn logo_cache_ttl_revalidate_and_miss_retry() {
    use crate::logo::{
        decide_logo_cache, LogoCacheDecision, LOGO_CACHE_TTL_SECS, LOGO_MISS_TTL_SECS,
    };
    let now = 2_000_000_000i64;
    let svg = "<svg xmlns='http://www.w3.org/2000/svg'></svg>";
    // TTL 內命中
    assert!(matches!(
        decide_logo_cache(Some("nvidia"), Some(svg), now - 100, None, now),
        LogoCacheDecision::Hit { .. }
    ));
    // 恰滿 30 天過期重抓，帶舊圖暫用
    match decide_logo_cache(
        Some("nvidia"),
        Some(svg),
        now - LOGO_CACHE_TTL_SECS,
        None,
        now,
    ) {
        LogoCacheDecision::Refetch { stale, .. } => {
            assert_eq!(stale.unwrap().1, svg);
        }
        other => panic!("過期應重抓，實際 {other:?}"),
    }
    // 快取內容壞掉（非 SVG）視為未快取重抓，不帶舊圖、附警告
    match decide_logo_cache(
        Some("nvidia"),
        Some("<html>evil</html>"),
        now - 100,
        None,
        now,
    ) {
        LogoCacheDecision::Refetch { stale, warning } => {
            assert!(stale.is_none());
            assert!(warning.is_some());
        }
        other => panic!("壞快取應重抓，實際 {other:?}"),
    }
    // 確定查無負快取 1 小時內不重打、過期可重試
    assert!(matches!(
        decide_logo_cache(None, None, now - 1800, Some("查無公司 logo"), now),
        LogoCacheDecision::MissFresh { .. }
    ));
    assert!(matches!(
        decide_logo_cache(
            None,
            None,
            now - LOGO_MISS_TTL_SECS,
            Some("查無公司 logo"),
            now
        ),
        LogoCacheDecision::Refetch { .. }
    ));
    // 暫時錯誤舊負快取（v0.1.3 寫入）立即重抓，不被 24 小時擋住
    assert!(matches!(
        decide_logo_cache(
            None,
            None,
            now - 60,
            Some("logo 搜尋網路失敗：timeout"),
            now
        ),
        LogoCacheDecision::Refetch { .. }
    ));
    assert!(crate::logo::is_definitive_logo_miss(
        "查無公司 logo（無符合的美股上市）"
    ));
    assert!(!crate::logo::is_definitive_logo_miss(
        "logo SVG 來源錯誤 HTTP 503"
    ));
}

#[test]
fn db_migration_v010_old_table_plus_seeded_recovers_all() {
    // v0.1.0 DB：舊表有代號 + seeded 旗標（種子時寫入），
    // v0.1.1 遷移誤判刪光建空清單。未遷移（無 migrated_v012）必遷移舊表。
    let dir = std::env::temp_dir().join(format!("rustview-test-v010-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("v010.db");
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let mut sql = String::from(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE watchlist (symbol TEXT PRIMARY KEY, sort INTEGER NOT NULL);
             INSERT INTO settings VALUES('watchlist_seeded','1');",
        );
        for (i, sym) in crate::db::SEED_WATCHLIST.iter().enumerate() {
            sql.push_str(&format!("INSERT INTO watchlist VALUES('{sym}',{i});"));
        }
        conn.execute_batch(&sql).unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(
        db.watchlist().unwrap(),
        crate::db::SEED_WATCHLIST,
        "舊表全遷移"
    );
    assert_eq!(db.1, crate::db::SEED_WATCHLIST, "救回清單供介面明示");
    drop(db);
    // 重開：已遷移，不重複救回
    let db = Db::open(&path).unwrap();
    assert_eq!(db.watchlist().unwrap(), crate::db::SEED_WATCHLIST);
    assert!(db.1.is_empty(), "已遷移重開不重報救回");
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn db_migration_v011_accident_recovers_missing_into_default() {
    // v0.1.1 DB：預設清單只剩 KO 與新增的 AXP，舊表代號仍在。
    // 升級須併回缺的代號、依舊表原序、AXP 接在後面。
    let dir = std::env::temp_dir().join(format!("rustview-test-v011-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("v011.db");
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let mut sql = String::from(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE watchlist (symbol TEXT PRIMARY KEY, sort INTEGER NOT NULL);
             CREATE TABLE watchlists (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, sort INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE watchlist_items (list_id INTEGER NOT NULL, symbol TEXT NOT NULL, sort INTEGER NOT NULL, PRIMARY KEY (list_id, symbol));
             INSERT INTO settings VALUES('watchlist_seeded','1');
             INSERT INTO watchlists VALUES(1,'預設清單',0);
             INSERT INTO watchlist_items VALUES(1,'KO',0);
             INSERT INTO watchlist_items VALUES(1,'AXP',1);",
        );
        for (i, sym) in crate::db::SEED_WATCHLIST.iter().enumerate() {
            sql.push_str(&format!("INSERT INTO watchlist VALUES('{sym}',{i});"));
        }
        conn.execute_batch(&sql).unwrap();
    }
    let db = Db::open(&path).unwrap();
    let list = db.watchlist().unwrap();
    let mut expected = crate::db::SEED_WATCHLIST.to_vec();
    expected.push("AXP");
    assert_eq!(list, expected, "依舊表原序，非舊表代號接在後面");
    assert_eq!(
        db.1.len(),
        crate::db::SEED_WATCHLIST.len() - 1,
        "KO 已在清單"
    );
    assert!(!db.1.contains(&"KO".to_string()));
    // 救回後刪光，重開不復活（migrated 旗標已寫入）
    for sym in db.watchlist().unwrap() {
        db.watchlist_remove(&sym).unwrap();
    }
    drop(db);
    let db = Db::open(&path).unwrap();
    assert!(db.watchlist().unwrap().is_empty(), "遷移後刪光不復活");
    assert!(db.1.is_empty());
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn db_migration_v010_deleted_all_not_reseeded() {
    // v0.1.0 刪光：舊表空 + seeded -> 空預設清單，不重種
    let dir = std::env::temp_dir().join(format!("rustview-test-v010empty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("empty.db");
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE watchlist (symbol TEXT PRIMARY KEY, sort INTEGER NOT NULL);
             INSERT INTO settings VALUES('watchlist_seeded','1');",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert!(db.watchlist().unwrap().is_empty(), "刪光不重種");
    assert!(db.1.is_empty());
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn validate_symbol_tightened_and_internal_setting_guard() {
    use crate::db::{is_internal_setting_key, validate_symbol};
    for ok in ["NVDA", "F", "BRK.B", "BRK-B", "BF.B", "^VIX", "^GSPC", "A1"] {
        assert!(validate_symbol(ok).is_ok(), "{ok} 應合法");
    }
    for bad in [
        "^^^", "...", "A..B", ".ABC", "ABC.", "-ABC", "ABC-", "A--B", "A.-B", "^", "^.A", "A^B",
        "^^VIX", "-", ".", "NV DA", "ES=F",
    ] {
        assert!(validate_symbol(bad).is_err(), "{bad:?} 應拒絕");
    }
    // 內部旗標不可外部覆寫；一般 key 可寫；超長 value 拒絕
    let db = Db::open_in_memory().unwrap();
    for key in [
        "watchlist_seeded",
        "prepost_migrated",
        "prepost_migrated_v011",
        "WATCHLIST_SEEDED",
        "foo_migrated",
        "watchlists_migrated_v012",
    ] {
        assert!(is_internal_setting_key(key), "{key}");
        assert!(db.set_setting(key, "0").is_err(), "{key} 應拒寫");
    }
    assert!(db.set_setting("ui_state", "{}").is_ok());
    assert!(db.set_setting("flags", &"x".repeat(1_000_001)).is_err());
    assert!(db.set_setting("", "x").is_err());
    // 旗標未被外部寫入動過
    assert_eq!(
        db.get_setting("watchlist_seeded").unwrap().as_deref(),
        Some("1")
    );
}

#[test]
fn nyse_calendar_rules_future_years() {
    use crate::eastern::{days_from_civil, nyse_early_close, nyse_holiday};
    let d = days_from_civil;
    // 固定假日與補休
    assert_eq!(nyse_holiday(d(2026, 7, 3)), Some("Independence Day")); // 7/4 週六補週五
    assert_eq!(nyse_holiday(d(2027, 7, 5)), Some("Independence Day")); // 7/4 週日補週一
    assert_eq!(nyse_holiday(d(2027, 12, 24)), Some("Christmas Day")); // 12/25 週六
    assert_eq!(
        nyse_holiday(d(2027, 6, 18)),
        Some("Juneteenth National Independence Day")
    );
    assert_eq!(nyse_holiday(d(2026, 4, 3)), Some("Good Friday"));
    assert_eq!(nyse_holiday(d(2026, 11, 26)), Some("Thanksgiving Day"));
    assert_eq!(
        nyse_holiday(d(2026, 1, 19)),
        Some("Martin Luther King Jr. Day")
    );
    assert_eq!(nyse_holiday(d(2026, 5, 25)), Some("Memorial Day"));
    // 元旦週六不補休：2027-12-31 全日交易、2028-01-01 週六非休市日
    assert_eq!(nyse_holiday(d(2027, 12, 31)), None);
    assert_eq!(nyse_holiday(d(2028, 1, 1)), None);
    assert_eq!(nyse_holiday(d(2027, 1, 1)), Some("New Year's Day"));
    // 提早收盤規則
    assert!(nyse_early_close(d(2026, 11, 27)), "感恩節次日");
    assert!(nyse_early_close(d(2026, 12, 24)), "聖誕夜週四");
    assert!(
        !nyse_early_close(d(2027, 12, 23)),
        "2027 聖誕夜補休、12/23 全日"
    );
    assert!(!nyse_early_close(d(2026, 7, 2)), "7/4 週六補休年無提早收盤");
    assert!(nyse_early_close(d(2028, 7, 3)), "7/4 週二，7/3 提早收盤");
    assert!(nyse_early_close(d(2030, 12, 24)), "未來年份推算");
    assert!(nyse_early_close(d(2035, 11, 23)), "2035 感恩節次日");
    // 正規盤判定：假日 10:00 非正規盤、提早收盤日 14:00 非正規盤、7/2/2026 14:00 是
    assert!(!is_regular_session(et_unix(2026, 7, 3, 10, 0)));
    assert!(!is_regular_session(et_unix(2026, 12, 24, 14, 0)));
    assert!(is_regular_session(et_unix(2026, 12, 24, 12, 0)));
    assert!(is_regular_session(et_unix(2026, 7, 2, 14, 0)));
    assert!(!is_regular_session(et_unix(2026, 12, 26, 10, 0)), "週六");
}

#[test]
fn clean_first_bar_unknown_volume_and_3pct_boundary() {
    use crate::yahoo::clean_extended_candles;
    let day = eastern::days_from_civil(2026, 12, 22); // 週二
    let at = |h: i64, m: i64| eastern::eastern_to_unix(day, h * 3600 + m * 60);
    let mut unknown = candle(at(8, 0), 100.0, 130.0, 70.0, 101.0, 0.0);
    unknown.volume = None;
    let candles = vec![
        // 第一根：盤外零量寬振幅垃圾（無基準）-> 丟棄，不污染基準
        candle(at(4, 0), 379.0, 390.0, 330.0, 379.4, 0.0),
        // 第二根盤外零量正常價：無基準夾回保留（不可因第一根 379 被判偏離丟棄）
        candle(at(5, 0), 345.2, 358.0, 340.0, 345.5, 0.0),
        // 未知量盤外根：原樣保留不夾不丟、單獨計數、不作基準
        unknown,
        // 正規盤建立基準 100
        candle(at(9, 30), 100.0, 101.0, 99.0, 100.0, 1_000_000.0),
        // 盤後零量恰 +3% 邊界：保留夾回
        candle(at(17, 0), 103.0, 120.0, 90.0, 103.0, 0.0),
        // 盤後零量 +3.01%：丟棄（基準仍 100，夾回根不更新基準）
        candle(at(18, 0), 103.01, 120.0, 90.0, 103.01, 0.0),
    ];
    let (out, stats) = clean_extended_candles(&candles);
    assert_eq!(stats.dropped, 2, "第一根垃圾 + 3.01% 根");
    assert_eq!(stats.clamped, 2, "第二根 + 恰3%根");
    assert_eq!(stats.unknown_volume, 1);
    assert_eq!(out.len(), 4);
    assert_eq!(out[0].close, 345.5, "第二根保留");
    assert_eq!(out[1].high, 130.0, "未知量根不夾改");
    assert_eq!(out[1].volume, None);
    assert_eq!(out[3].high, 103.0, "恰3%夾回保留");
}

#[test]
fn parse_chart_volume_null_is_unknown_not_zero() {
    let value: serde_json::Value = serde_json::json!({
        "chart": {"result": [{
            "meta": {"symbol": "NVDA"},
            "timestamp": [1000, 2000, 3000],
            "indicators": {"quote": [{
                "open": [10.0, 10.0, 10.0], "high": [11.0, 11.0, 11.0],
                "low": [9.0, 9.0, 9.0], "close": [10.5, 10.5, 10.5],
                "volume": [null, 0, 200]
            }]}
        }]}
    });
    let data = parse_chart(&value, "30m").unwrap();
    assert_eq!(data.candles[0].volume, None, "null = 未知");
    assert_eq!(data.candles[1].volume, Some(0.0), "0 = 零成交");
    assert_eq!(data.candles[2].volume, Some(200.0));
    // 指標：未知量不入 VWAP/OBV 加總冒充
    let v = vwap(&data.candles);
    assert_eq!(v[0], None, "未知量 VWAP 無值");
    assert!(v[2].is_some());
}

#[test]
fn aggregate_4h_excludes_weekend_holiday_early_close() {
    // 2026-12-24 提早收盤（週四）：09:30..15:30 根，13:00 後不入桶，僅第一桶
    let early: Vec<Candle> = [
        (9, 30),
        (10, 30),
        (11, 30),
        (12, 30),
        (13, 30),
        (14, 30),
        (15, 30),
    ]
    .iter()
    .enumerate()
    .map(|(i, (h, m))| {
        candle(
            et_unix(2026, 12, 24, *h, *m),
            100.0 + i as f64,
            105.0,
            95.0,
            101.0 + i as f64,
            10.0,
        )
    })
    .collect();
    let agg = aggregate_4h_eastern(&early);
    assert_eq!(agg.len(), 1, "提早收盤日僅第一桶");
    approx(agg[0].volume, 40.0);
    approx(Some(agg[0].close), 104.0);
    // 假日 2026-12-25（週五）與週六根全排除
    let holiday = vec![
        candle(
            et_unix(2026, 12, 25, 10, 0),
            100.0,
            105.0,
            95.0,
            101.0,
            10.0,
        ),
        candle(
            et_unix(2026, 12, 26, 10, 0),
            100.0,
            105.0,
            95.0,
            101.0,
            10.0,
        ),
        candle(
            et_unix(2026, 12, 28, 10, 0),
            100.0,
            105.0,
            95.0,
            101.0,
            10.0,
        ), // 週一
    ];
    let agg = aggregate_4h_eastern(&holiday);
    assert_eq!(agg.len(), 1, "假日/週末不入桶");
    assert_eq!(agg[0].time, et_unix(2026, 12, 28, 9, 30));
    // 聚合量全未知回 None、部分未知回已知合計
    let mut a = candle(et_unix(2026, 12, 28, 9, 30), 100.0, 105.0, 95.0, 101.0, 0.0);
    a.volume = None;
    let mut b = candle(
        et_unix(2026, 12, 28, 10, 30),
        101.0,
        106.0,
        96.0,
        102.0,
        0.0,
    );
    b.volume = None;
    assert_eq!(aggregate_4h_eastern(&[a, b])[0].volume, None);
    b.volume = Some(30.0);
    assert_eq!(aggregate_4h_eastern(&[a, b])[0].volume, Some(30.0));
}

#[test]
fn dividend_same_day_merge_discontinued_annual_and_future() {
    use crate::dividend::{build_dividend_info, parse_dividend_response, parse_dividends};
    let now = 1_800_000_000i64;
    let day = 86_400i64;
    // 同日多筆（特別+定期）合併合計
    let json = serde_json::json!({"chart":{"result":[{"meta":{"regularMarketPrice":50.0,"currency":"USD"},
    "events":{"dividends":{
        "1":{"amount":0.25,"date":now-10*day},
        "2":{"amount":1.00,"date":now-10*day},
        "3":{"amount":0.25,"date":now-101*day}
    }}}]}});
    let parsed = parse_dividends(&json);
    assert_eq!(parsed.len(), 2);
    assert!(
        (parsed[1].1 - 1.25).abs() < 1e-9,
        "同日合計 1.25，實際 {}",
        parsed[1].1
    );
    // 停配：季配歷史但最後除息 400 天前 -> 可能停配、不推估
    let stopped: Vec<(i64, f64)> = (0..8)
        .map(|i| (now - 400 * day - (7 - i) * 91 * day, 0.4))
        .collect();
    let info = build_dividend_info("X", &stopped, Some(50.0), now, "USD");
    assert!(info.possibly_discontinued);
    assert_eq!(info.next_estimated_date, None);
    assert!(info.note.as_deref().unwrap_or("").contains("停配"));
    // 不定期不推估
    let irregular = vec![
        (now - 600 * day, 1.0),
        (now - 560 * day, 1.0),
        (now - 300 * day, 1.0),
        (now - 30 * day, 1.0),
    ];
    let info = build_dividend_info("X", &irregular, None, now, "USD");
    assert_eq!(info.frequency, "不定期");
    assert_eq!(info.next_estimated_date, None);
    // 年配（5y 資料 5 筆）：頻率年配、推估在未來一年內
    let annual: Vec<(i64, f64)> = (0..5)
        .map(|i| (now - 60 * day - (4 - i) * 365 * day, 2.0))
        .collect();
    let info = build_dividend_info("X", &annual, Some(100.0), now, "USD");
    assert_eq!(info.frequency, "年配");
    let next = info.next_estimated_date.unwrap();
    assert!(next > now && next <= now + 365 * day);
    assert!(!info.possibly_discontinued);
    // 未來日期紀錄不當最近除息
    let with_future = vec![(now - 30 * day, 0.5), (now + 30 * day, 9.9)];
    let info = build_dividend_info("X", &with_future, None, now, "USD");
    assert_eq!(info.last_date, Some(now - 30 * day));
    assert_eq!(info.last_amount, Some(0.5));
    assert_eq!(info.history_count, 1);
    assert!(info.note.as_deref().unwrap_or("").contains("未來"));
    // result null / error -> Err，不誤報無配息；無 events -> 真無配息
    assert!(parse_dividend_response(&serde_json::json!(
        {"chart":{"result":null,"error":{"code":"Not Found","description":"No data found"}}}
    ))
    .is_err());
    assert!(
        parse_dividend_response(&serde_json::json!({"chart":{"result":null,"error":null}}))
            .is_err()
    );
    let (hist, _, _) = parse_dividend_response(&serde_json::json!(
        {"chart":{"result":[{"meta":{"regularMarketPrice":10.0}}],"error":null}}
    ))
    .unwrap();
    assert!(hist.is_empty(), "result 存在無 events = 無配息");
}

#[test]
fn oscillator_short_data_never_strong_buy_v014() {
    // 3 根上升：舊版 MACD/BBP 投票判強力買入；v0.1.4 全資料不足
    let r = technical_rating(&series_candles(&[100.0, 101.0, 102.0]));
    assert_eq!(r.oscillators.score, None);
    assert_eq!(r.oscillators.label, "資料不足");
    assert_eq!(r.summary.label, "資料不足");
    // 逐指標最少根數邊界：剛好達標才有值（MACD 35、BBP 50、Momentum 12）
    for (bars, name) in [
        (35usize, "MACD (12, 26)"),
        (50, "Bull Bear Power"),
        (12, "Momentum (10)"),
    ] {
        let closes: Vec<f64> = (0..bars).map(|i| 100.0 + i as f64 * 0.7).collect();
        let r = technical_rating(&series_candles(&closes));
        let row = r.oscillator_rows.iter().find(|x| x.name == name).unwrap();
        assert!(row.value.is_some(), "{name} {bars} 根應有值");
        let closes: Vec<f64> = (0..bars - 1).map(|i| 100.0 + i as f64 * 0.7).collect();
        let r = technical_rating(&series_candles(&closes));
        let row = r.oscillator_rows.iter().find(|x| x.name == name).unwrap();
        assert_eq!(row.value, None, "{name} {} 根應資料不足", bars - 1);
        assert_eq!(row.vote, Vote::Insufficient);
    }
}

#[test]
fn watchlist_name_errors_classified_v014() {
    let db = Db::open_in_memory().unwrap();
    let a = db.watchlist_create("甲清單").unwrap();
    let dup = db.watchlist_create("甲清單").unwrap_err().to_string();
    assert!(dup.contains("清單名稱已存在"), "{dup}");
    let b = db.watchlist_create("乙清單").unwrap();
    let dup2 = db.watchlist_rename(b.id, "甲清單").unwrap_err().to_string();
    assert!(dup2.contains("清單名稱已存在"), "{dup2}");
    let missing = db
        .watchlist_rename(999_999, "新名")
        .unwrap_err()
        .to_string();
    assert!(missing.contains("找不到清單"), "{missing}");
    assert!(
        !missing.contains("已存在"),
        "非重複錯誤不得誤報已存在：{missing}"
    );
    let _ = a;
}

#[test]
fn vwma_unknown_volume_not_zero_weight_v014() {
    let mut candles = series_candles(&[100.0; 25]);
    for c in &mut candles {
        c.volume = Some(1000.0);
    }
    assert!(last_some(&vwma(&candles, 20)).is_some());
    candles[24].volume = None; // 窗內未知量
    assert_eq!(vwma(&candles, 20)[24], None, "未知量不當 0 權重");
}

#[test]
fn db_bookmark_and_reorder_v016() {
    let db = Db::open_in_memory().unwrap();
    let lists = db.watchlists().unwrap();
    let id = lists[0].id;
    assert!(lists[0].bookmarks.is_empty());
    let bm = db.watchlist_set_bookmark(id, "axp", "red").err();
    assert!(bm.is_some(), "不在清單的代號設書籤應錯誤");
    let bm = db.watchlist_set_bookmark(id, "NVDA", "red").unwrap();
    assert_eq!(bm.get("NVDA").map(|s| s.as_str()), Some("red"));
    assert!(
        db.watchlist_set_bookmark(id, "NVDA", "pink").is_err(),
        "非法顏色拒絕"
    );
    // 第二份清單同代號書籤獨立
    let tech = db.watchlist_create("科技").unwrap();
    db.watchlist_add_to(tech.id, "NVDA").unwrap();
    db.watchlist_set_bookmark(tech.id, "NVDA", "blue").unwrap();
    let lists = db.watchlists().unwrap();
    assert_eq!(
        lists[0].bookmarks.get("NVDA").map(|s| s.as_str()),
        Some("red")
    );
    assert_eq!(
        lists[1].bookmarks.get("NVDA").map(|s| s.as_str()),
        Some("blue")
    );
    // 重排：完整排列才接受，書籤隨列保留
    let mut order = lists[0].symbols.clone();
    order.reverse();
    let after = db.watchlist_reorder(id, &order).unwrap();
    assert_eq!(after, order);
    assert_eq!(
        db.watchlists().unwrap()[0]
            .bookmarks
            .get("NVDA")
            .map(|s| s.as_str()),
        Some("red")
    );
    assert!(db.watchlist_reorder(id, &order[..3]).is_err(), "缺檔拒絕");
    let mut dup = order.clone();
    dup[0] = dup[1].clone();
    assert!(db.watchlist_reorder(id, &dup).is_err(), "重複拒絕");
    assert_eq!(db.watchlist().unwrap(), order, "拒絕後順序不變");
    // 移除書籤
    let bm = db.watchlist_set_bookmark(id, "NVDA", "none").unwrap();
    assert!(!bm.contains_key("NVDA"));
}

#[test]
fn db_bookmark_column_and_legacy_flags_migration_v016() {
    // 舊 DB：watchlist_items 無 bookmark 欄 + 全域 flags 設定
    let path = std::env::temp_dir().join(format!("rustview-v016-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO settings VALUES('watchlist_seeded','1');
             INSERT INTO settings VALUES('watchlists_migrated_v012','1');
             INSERT INTO settings VALUES('flags','{\"AXP\":\"#ef5350\",\"CSCO\":\"#2962ff\",\"NVDA\":\"#787b86\"}');
             CREATE TABLE watchlist (symbol TEXT PRIMARY KEY, sort INTEGER NOT NULL);
             CREATE TABLE watchlists (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, sort INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE watchlist_items (list_id INTEGER NOT NULL, symbol TEXT NOT NULL, sort INTEGER NOT NULL, PRIMARY KEY (list_id, symbol));
             INSERT INTO watchlists VALUES(1,'預設清單',0);
             INSERT INTO watchlist_items VALUES(1,'AXP',0),(1,'CSCO',1),(1,'NVDA',2);",
        ).unwrap();
    }
    let db = Db::open(&path).unwrap();
    let lists = db.watchlists().unwrap();
    assert_eq!(
        lists[0].symbols,
        vec!["AXP", "CSCO", "NVDA"],
        "遷移不丟清單"
    );
    assert_eq!(
        lists[0].bookmarks.get("AXP").map(|s| s.as_str()),
        Some("red")
    );
    assert_eq!(
        lists[0].bookmarks.get("CSCO").map(|s| s.as_str()),
        Some("blue")
    );
    assert!(!lists[0].bookmarks.contains_key("NVDA"), "灰色視為無書籤");
    drop(db);
    // 重開不重跑遷移：使用者移除書籤後不復活
    let db = Db::open(&path).unwrap();
    db.watchlist_set_bookmark(1, "AXP", "none").unwrap();
    drop(db);
    let db = Db::open(&path).unwrap();
    assert!(!db.watchlists().unwrap()[0].bookmarks.contains_key("AXP"));
    drop(db);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn ma_drawn_only_when_enabled() {
    let candles = series_candles(&(0..150).map(|i| 100.0 + i as f64).collect::<Vec<_>>());
    let mut s = IndicatorSettings::default();
    assert!(!s.ma);
    let b = build_bundle(&candles, &s, "30m");
    assert!(b.overlay.iter().all(|l| !l.name.starts_with("MA")));
    s.ma = true;
    s.ma_periods = vec![5, 60];
    let b = build_bundle(&candles, &s, "30m");
    let names: Vec<&str> = b.overlay.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, vec!["MA5", "MA60"]);
}

/// 暫時性錯誤自動重試；404 等確定錯誤不重試
#[test]
fn get_json_retries_transient_failures_only() {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let serve = |replies: Vec<&'static str>| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hits);
        std::thread::spawn(move || {
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                counter.fetch_add(1, Ordering::SeqCst);
                let _ = stream.read(&mut [0u8; 2048]);
                let _ = stream.write_all(reply.as_bytes()); // 空字串 = 直接斷線
            }
        });
        (url, hits)
    };
    const OK: &str = "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\n{\"a\": 1}";
    const BUSY: &str =
        "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    const GONE: &str = "HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";

    let (url, hits) = serve(vec!["", BUSY, OK]);
    assert_eq!(crate::yahoo::get_json_public(&url).unwrap()["a"], 1);
    assert_eq!(hits.load(Ordering::SeqCst), 3);

    let (url, hits) = serve(vec![GONE, OK]);
    let err = crate::yahoo::get_json_public(&url).unwrap_err();
    assert!(err.to_string().contains("代號不存在"));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

/// 報價每批最多 20 檔，且不漏檔
#[test]
fn spark_batches_respect_symbol_limit() {
    let symbols: Vec<String> = (0..45).map(|i| format!("S{i}")).collect();
    let batches = spark_urls(&symbols);
    let sizes: Vec<usize> = batches.iter().map(|(c, _)| c.len()).collect();
    assert_eq!(sizes, vec![20, 20, 5]);
    let joined: Vec<String> = batches.iter().flat_map(|(c, _)| c.to_vec()).collect();
    assert_eq!(joined, symbols);
    assert!(batches[2].1.contains("symbols=S40,S41,S42,S43,S44&"));
}

/* ---------- Finnhub 即時報價 ---------- */

/// 模擬 Finnhub：依代號回應，並記錄收到的請求
fn mock_finnhub() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = std::sync::Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let auth = req.to_lowercase().contains("x-finnhub-token: goodkey1234");
            let (status, body) = if !auth {
                ("401 Unauthorized", r#"{"error":"Invalid API key."}"#)
            } else if req.contains("symbol=LIMIT") {
                ("429 Too Many Requests", r#"{"error":"API limit reached."}"#)
            } else if req.contains("symbol=NONE") {
                (
                    "200 OK",
                    r#"{"c":0,"d":null,"dp":null,"h":0,"l":0,"o":0,"pc":0,"t":0}"#,
                )
            } else {
                (
                    "200 OK",
                    r#"{"c":110,"d":10,"dp":10,"h":111,"l":99,"o":100,"pc":100,"t":2000}"#,
                )
            };
            log.lock().unwrap().push(req);
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (base, seen)
}

fn yahoo_quote(symbol: &str, price: f64, time: i64) -> crate::models::Quote {
    let mut q = missing_quote(symbol);
    q.error = None;
    q.price = Some(price);
    q.prev_close = Some(90.0);
    q.volume = Some(5.0);
    q.market_time = Some(time);
    q
}

#[test]
fn finnhub_overlays_yahoo_and_falls_back() {
    use crate::finnhub::*;
    let (base, seen) = mock_finnhub();
    let live_state = std::sync::Mutex::new(Live::default());
    let now = et_unix(2026, 12, 22, 11, 0); // 盤中
    let symbols: Vec<String> = ["AAPL", "^VIX", "NONE", "BRK-B", "NEWER"]
        .map(String::from)
        .to_vec();
    let (live, notice) = fetch_live_at(&base, "goodkey1234", &symbols, &live_state, now);
    assert!(notice.is_none());
    assert!(live[0].is_some() && live[3].is_some());
    assert!(live[1].is_none(), "指數不送 Finnhub");
    assert!(live[2].is_none(), "全 0 = 查無，不當成價格");
    let reqs = seen.lock().unwrap().join("\n");
    assert!(reqs.contains("symbol=BRK.B") && !reqs.contains("VIX"));
    assert!(!reqs.contains("token="), "金鑰只放標頭，不進網址");

    let yahoo = vec![
        yahoo_quote("AAPL", 105.0, 1000),
        yahoo_quote("^VIX", 15.0, 1000),
        yahoo_quote("NONE", 7.0, 1000),
        yahoo_quote("BRK-B", 105.0, 1000),
        yahoo_quote("NEWER", 120.0, 3000),
    ];
    let q = merge(&symbols, Ok(yahoo), &live).unwrap();
    approx(q[0].price, 110.0);
    approx(q[0].change, 10.0);
    approx(q[0].change_pct, 10.0);
    approx(q[0].volume, 5.0); // 成交量仍取自 Yahoo
    assert!(q[0].realtime && q[3].realtime);
    approx(q[1].price, 15.0);
    approx(q[2].price, 7.0);
    approx(q[4].price, 120.0); // Yahoo 較新時不被舊價蓋掉
    assert!(!q[1].realtime && !q[2].realtime && !q[4].realtime);

    // 收盤後 Finnhub 時間比 Yahoo 早幾十秒，仍是同一筆收盤價，應採用且時間不倒退
    let one = [symbols[0].clone()];
    let q = merge(&one, Ok(vec![yahoo_quote("AAPL", 110.0, 2038)]), &live[..1]).unwrap();
    assert!(q[0].realtime);
    assert_eq!(q[0].market_time, Some(2038));

    // Yahoo 整批失敗：有即時價的仍顯示，其餘標示查無
    let q = merge(&symbols, Err(anyhow::anyhow!("斷線")), &live).unwrap();
    approx(q[0].price, 110.0);
    assert!(q[0].error.is_none() && q[1].error.is_some());
    // 兩邊都沒有才算失敗
    assert!(merge(&symbols, Err(anyhow::anyhow!("斷線")), &[None; 5]).is_err());
}

#[test]
fn finnhub_auth_and_rate_limit_handling() {
    use crate::finnhub::*;
    let (base, seen) = mock_finnhub();
    let live_state = std::sync::Mutex::new(Live::default());
    let now = et_unix(2026, 12, 22, 11, 0); // 盤中
    let one = |s: &str| vec![s.to_string()];
    let (live, notice) = fetch_live_at(&base, "wrongkey1234", &one("AAPL"), &live_state, now);
    assert!(live[0].is_none() && notice.unwrap().contains("失效"));
    // 429 後冷卻，不再送出請求
    let (_, notice) = fetch_live_at(&base, "goodkey1234", &one("LIMIT"), &live_state, now);
    assert!(notice.unwrap().contains("額度"));
    let before = seen.lock().unwrap().len();
    let (live, notice) = fetch_live_at(&base, "goodkey1234", &one("AAPL"), &live_state, now);
    assert!(live[0].is_none() && notice.is_none());
    assert_eq!(seen.lock().unwrap().len(), before);

    assert!(check_key_at(&base, "goodkey1234").is_ok());
    let err = check_key_at(&base, "wrongkey1234").unwrap_err().to_string();
    assert!(
        err.contains("不接受") && !err.contains("wrongkey"),
        "錯誤訊息不含金鑰"
    );
    for bad in ["", "short", "has space in key", "\"quoted12345\""] {
        assert!(validate_key(bad).is_err());
    }
}

#[test]
fn finnhub_limiter_stays_under_quota() {
    use crate::finnhub::Limiter;
    use std::time::{Duration, Instant};
    let mut l = Limiter::default();
    let t = Instant::now();
    let at = |s: u64| t + Duration::from_secs(s);
    assert_eq!(l.take(15, t), 15);
    assert_eq!(l.take(15, at(30)), 15);
    assert_eq!(l.take(15, at(45)), 0, "一分鐘內滿 30 次");
    assert_eq!(l.take(15, at(60)), 15, "舊的過期後釋出");
    l.block(at(60));
    assert_eq!(l.take(1, at(100)), 0);
    assert_eq!(l.take(1, at(121)), 1);
}

#[test]
fn finnhub_key_isolated_from_generic_settings() {
    let db = Db::open_in_memory().unwrap();
    assert_eq!(db.finnhub_key().unwrap(), None);
    db.set_finnhub_key(Some("goodkey1234")).unwrap();
    assert_eq!(db.finnhub_key().unwrap().as_deref(), Some("goodkey1234"));
    assert!(db.set_setting("finnhub_api_key", "x").is_err());
    db.set_finnhub_key(None).unwrap();
    assert_eq!(db.finnhub_key().unwrap(), None);
}

/// 清單超過單輪上限時輪流更新，已有的即時價沿用，不會整批退回 Yahoo
#[test]
fn finnhub_rotates_and_reuses_cache() {
    use crate::finnhub::*;
    let (base, seen) = mock_finnhub();
    let state = std::sync::Mutex::new(Live::default());
    let symbols: Vec<String> = (0..22).map(|i| format!("S{i}")).collect();
    let count = |l: &[Option<LiveQuote>]| l.iter().flatten().count();
    let now = et_unix(2026, 12, 22, 11, 0);
    let (l, _) = fetch_live_at(&base, "goodkey1234", &symbols, &state, now);
    assert_eq!(count(&l), 15);
    let (l, _) = fetch_live_at(&base, "goodkey1234", &symbols, &state, now + 30);
    assert_eq!(count(&l), 22, "第二輪補齊其餘 7 檔");
    let hits = |s: &str| {
        let pat = format!("symbol={s} ");
        seen.lock()
            .unwrap()
            .iter()
            .filter(|r| r.contains(&pat))
            .count()
    };
    assert_eq!(
        (hits("S0"), hits("S21"), hits("S14")),
        (2, 1, 1),
        "第一檔每輪更新"
    );
    // 額度用完：沿用上次結果，不送請求
    let sent = seen.lock().unwrap().len();
    assert_eq!(sent, 30);
    let (l, notice) = fetch_live_at(&base, "goodkey1234", &symbols, &state, now + 45);
    assert_eq!(count(&l), 22);
    assert!(notice.is_none());
    assert_eq!(seen.lock().unwrap().len(), sent);
}

/// 休市期間抓過一次就不再耗額度；開盤或新的收盤後才重抓
#[test]
fn finnhub_does_not_poll_while_market_closed() {
    use crate::finnhub::*;
    let (base, seen) = mock_finnhub();
    let one = vec!["AAPL".to_string()];
    let calls = |state: &std::sync::Mutex<Live>, now: i64| {
        let before = seen.lock().unwrap().len();
        let (l, _) = fetch_live_at(&base, "goodkey1234", &one, state, now);
        assert!(l[0].is_some());
        seen.lock().unwrap().len() - before
    };
    let state = std::sync::Mutex::new(Live::default());
    assert_eq!(calls(&state, et_unix(2026, 12, 21, 16, 2)), 1);
    assert_eq!(
        calls(&state, et_unix(2026, 12, 21, 16, 6)),
        1,
        "收盤價定案前再確認"
    );
    assert_eq!(calls(&state, et_unix(2026, 12, 21, 19, 0)), 0);
    assert_eq!(calls(&state, et_unix(2026, 12, 22, 7, 30)), 0, "隔日盤前");
    assert_eq!(calls(&state, et_unix(2026, 12, 22, 9, 30)), 1, "開盤");
    assert_eq!(calls(&state, et_unix(2026, 12, 22, 9, 31)), 1);
}

/// 盤中不可用過舊的即時價蓋掉 Yahoo 較新的價格
#[test]
fn finnhub_stale_price_does_not_override_newer_yahoo() {
    use crate::finnhub::*;
    let t = et_unix(2026, 12, 22, 11, 0);
    let live = LiveQuote {
        price: 110.0,
        prev_close: Some(100.0),
        day_high: None,
        day_low: None,
        time: Some(t),
    };
    let applied = |yahoo_time: i64| {
        let mut q = yahoo_quote("AAPL", 105.0, yahoo_time);
        apply(&mut q, &live);
        q.realtime
    };
    assert!(applied(t - 900) && applied(t + 60));
    assert!(!applied(t + 120));
}
