use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Candle {
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    /// 成交量；None = 來源未提供（未知），與 Some(0.0) 零成交嚴格區分。
    /// 未知量不可當 0 參與清洗判定（零量 indicative 偵測）或指標加總冒充。
    /// JSON 序列化為 null，前端顯示/繪圖須處理 null。
    #[serde(default)]
    pub volume: Option<f64>,
}

/// 聚合加總成交量：任一已知即回已知部分合計；全未知回 None（不冒充 0）。
pub fn sum_volume(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x + y),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SymbolMeta {
    pub symbol: String,
    pub name: String,
    pub exchange: String,
    pub full_exchange: String,
    pub currency: String,
    pub instrument_type: String,
    pub price: Option<f64>,
    pub prev_close: Option<f64>,
    /// spark 補昨收失敗原因（v0.1.4 明示不靜默）；成功為 None
    #[serde(default)]
    pub prev_close_error: Option<String>,
    pub day_high: Option<f64>,
    pub day_low: Option<f64>,
    pub volume: Option<f64>,
    pub week52_high: Option<f64>,
    pub week52_low: Option<f64>,
    pub market_time: Option<i64>,
    pub gmtoffset: i64,
    pub timezone: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartData {
    pub meta: SymbolMeta,
    pub candles: Vec<Candle>,
    pub interval: String,
    /// 分鐘/4h 週期另外抓的日線（樞軸點前一交易日基準用）；其他週期為空
    #[serde(default)]
    pub daily_candles: Vec<Candle>,
    /// 日線抓取失敗原因（不擋主圖，樞軸點顯示資料不足並附此原因）
    #[serde(default)]
    pub daily_error: Option<String>,
    /// 盤前盤後清洗統計（v0.1.1）：夾回 high/low 的根數 / 丟棄的垃圾根數
    #[serde(default)]
    pub cleaned_clamped: usize,
    #[serde(default)]
    pub cleaned_dropped: usize,
    /// 清洗時成交量未知的根數（保留原樣、不夾不丟，與零量分開計）
    #[serde(default)]
    pub cleaned_unknown_volume: usize,
    /// 清洗計數口徑說明（如 4h 為聚合前 60m 根數）；未清洗時 None
    #[serde(default)]
    pub cleaned_note: Option<String>,
    /// 來源 null OHLC / 重複時間被濾掉的根數（v0.1.4 明示不靜默丟資料）
    #[serde(default)]
    pub dropped_null_candles: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quote {
    pub symbol: String,
    pub name: String,
    pub price: Option<f64>,
    pub prev_close: Option<f64>,
    pub change: Option<f64>,
    pub change_pct: Option<f64>,
    pub volume: Option<f64>,
    pub day_high: Option<f64>,
    pub day_low: Option<f64>,
    pub market_time: Option<i64>,
    /// 盤前價：spark meta 實測（2026-12-22）無 preMarketPrice 欄位，通常為 None；
    /// 若來源日後提供該欄位會自動帶入。介面須揭露盤前盤後價可能缺失，不可假造。
    #[serde(default)]
    pub pre_price: Option<f64>,
    /// 盤後價：同 pre_price，spark meta 實測無 postMarketPrice 欄位，通常為 None
    #[serde(default)]
    pub post_price: Option<f64>,
    /// 延長時段最新價（Yahoo fulldayPrice，涵蓋盤前/盤後；來源無成交時間戳、
    /// 無法區分盤前或盤後，介面須明示新舊、不得當即時現價）
    #[serde(default)]
    pub extended_price: Option<f64>,
    /// extended_price 的來源成交時間：spark meta 無此欄位，恆 None（不假造）
    #[serde(default)]
    pub extended_price_time: Option<i64>,
    /// 本程式抓到 extended_price 的時間（unix 秒），介面標示抓取時間與新舊
    #[serde(default)]
    pub extended_price_fetched_at: Option<i64>,
    /// true = 現價來自 Finnhub 即時報價；false = Yahoo（可能延遲）
    #[serde(default)]
    pub realtime: bool,
    /// 查無報價時為 Some(原因)，介面明示，不丟列
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub symbol: String,
    pub name: String,
    pub exchange: String,
    pub quote_type: String,
}

/// 指標設定（持久保存於 SQLite settings 表，JSON）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct IndicatorSettings {
    pub ma: bool,
    pub ma_periods: Vec<usize>,
    #[serde(default)]
    pub defaults_version: u32,
    pub ema: bool,
    pub ema_periods: Vec<usize>,
    pub bollinger: bool,
    pub bollinger_period: usize,
    pub bollinger_mult: f64,
    pub envelope: bool,
    pub envelope_period: usize,
    pub envelope_pct: f64,
    pub vwap: bool,
    pub rsi: bool,
    pub macd: bool,
    pub stochastic: bool,
    pub cci: bool,
    pub adx: bool,
    pub atr: bool,
    pub obv: bool,
    pub volume: bool,
}

impl Default for IndicatorSettings {
    fn default() -> Self {
        Self {
            ma: false,
            ma_periods: vec![5, 10, 20, 60],
            defaults_version: 18,
            ema: false,
            ema_periods: vec![12, 26],
            bollinger: false,
            bollinger_period: 20,
            bollinger_mult: 2.0,
            envelope: true,
            envelope_period: 100,
            envelope_pct: 2.5,
            vwap: false,
            rsi: true,
            macd: false,
            stochastic: false,
            cci: false,
            adx: false,
            atr: false,
            obv: false,
            volume: true,
        }
    }
}

/// 一條指標線（已濾掉 None，time 為 unix 秒）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesLine {
    pub name: String,
    pub points: Vec<SeriesPoint>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SeriesPoint {
    pub time: i64,
    pub value: f64,
}

/// 帶狀指標（Envelope/布林）：藍上下軌 + 帶狀填色 + 橘中軌，圖例 label 如
/// 「Env 100 2.5 close」「BB 20 2 close」
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BandData {
    pub name: String,
    pub label: String,
    pub upper: Vec<SeriesPoint>,
    pub mid: Vec<SeriesPoint>,
    pub lower: Vec<SeriesPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IndicatorBundle {
    /// 疊在主圖的線（MA/EMA/VWAP）
    pub overlay: Vec<SeriesLine>,
    /// 帶狀指標（Envelope/布林），前端 custom series 填色
    #[serde(default)]
    pub bands: Vec<BandData>,
    /// 副圖：(副圖名稱, 線群, 水平參考線)
    pub panes: Vec<PaneData>,
    /// 圖例用最後值：(名稱, 值)
    pub last_values: Vec<(String, f64)>,
    /// 指標停用等提示（前端 toast/提示列顯示），如 VWAP 在日線以上停用
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaneData {
    pub name: String,
    pub lines: Vec<SeriesLine>,
    pub guides: Vec<f64>,
    pub histogram: Option<SeriesLine>,
}
