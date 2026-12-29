//! 本機 SQLite 持久化：Watch List、設定、畫線、提醒、命名版面。無個資/token。
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const SEED_WATCHLIST: &[&str] = &[
    "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "JPM", "KO", "SPY",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Drawing {
    pub id: i64,
    pub symbol: String,
    pub kind: String,
    /// JSON: [{"time":..,"price":..}, ...]
    pub points: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alert {
    pub id: i64,
    pub symbol: String,
    /// "above" 上穿 / "below" 下穿
    pub direction: String,
    pub price: f64,
    pub created_at: i64,
    pub triggered_at: Option<i64>,
    pub active: bool,
}

/// 代號格式驗證（與前端 validateSymbol 同一規則，須同步）：1-15 字元，
/// 只允許英數字與 ^ . -（指數 ^VIX/^GSPC、類股 BRK.B/BRK-B）；不允許 =
/// （期貨代號不在美股範圍，避免存得進提醒卻對不到報價）。
/// 收緊規則：^ 只能在開頭且至多一個、其後須英數字；. 與 - 不可在首尾、
/// 不可連續（含 .- 混連）；至少一個英數字。拒 ^^^、...、A..B、.ABC、ABC. 等。
/// 呼叫端先 normalize 大寫（watchlist add/remove 內部亦會正規化）。
pub fn validate_symbol(symbol: &str) -> Result<()> {
    let n = symbol.chars().count();
    if n == 0 || n > 15 {
        return Err(anyhow!("代號長度須為 1-15 字元：{symbol:?}"));
    }
    if !symbol
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '^' | '.' | '-'))
    {
        return Err(anyhow!(
            "代號含非法字元（只允許英數字與 ^ . -）：{symbol:?}"
        ));
    }
    let body = symbol.strip_prefix('^').unwrap_or(symbol);
    if body.is_empty()
        || body.contains('^')
        || !body
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        || !body
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        || body
            .chars()
            .zip(body.chars().skip(1))
            .any(|(a, b)| !a.is_ascii_alphanumeric() && !b.is_ascii_alphanumeric())
    {
        return Err(anyhow!(
            "代號格式不合法（^ 僅限開頭一個、. - 不可在首尾或連續）：{symbol:?}"
        ));
    }
    Ok(())
}

/// 代號正規化：去頭尾空白、轉大寫（add/remove/alert 共用，避免存 A 刪 a 對不上）
pub fn normalize_symbol_input(symbol: &str) -> String {
    symbol.trim().to_uppercase()
}

/// Finnhub 金鑰的設定名；只能經 finnhub_key／set_finnhub_key 存取，通用設定指令讀寫皆拒
pub const FINNHUB_KEY_SETTING: &str = "finnhub_api_key";

/// 內部旗標 key：外部 set_setting 不可覆寫（覆寫會使種子復活/遷移重跑）。
/// 含已知旗標與 *_seeded / *_migrated 後綴（大小寫不敏感）。
pub fn is_internal_setting_key(key: &str) -> bool {
    let k = key.trim().to_ascii_lowercase();
    matches!(
        k.as_str(),
        "watchlist_seeded"
            | "prepost_migrated"
            | "prepost_migrated_v011"
            | "watchlists_migrated"
            | "watchlists_migrated_v012"
            | "flags_migrated_v016"
            | FINNHUB_KEY_SETTING
    ) || k.ends_with("_seeded")
        || k.ends_with("_migrated")
        || k.ends_with("_migrated_v011")
        || k.ends_with("_migrated_v012")
}

/// logo 快取一列：svg 為 None 表示查無/失敗（fetched_at 供 24 小時內不重抓）。
#[derive(Debug, Clone)]
pub struct LogoCacheEntry {
    pub logoid: Option<String>,
    pub svg: Option<String>,
    pub fetched_at: i64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchlistInfo {
    pub id: i64,
    pub name: String,
    pub symbols: Vec<String>,
    /// v0.1.6 每清單每代號書籤顏色（red/blue/green/yellow/purple），無書籤不在 map 內
    pub bookmarks: std::collections::BTreeMap<String, String>,
}

/// v0.1.6 書籤顏色（TradingView 色票名），none 表示移除書籤
pub const BOOKMARK_COLORS: &[&str] = &["red", "blue", "green", "yellow", "purple"];

/// 第二欄：本次開啟遷移救回的舊表代號（v0.1.2 遷移救回，介面 toast 明示；
/// 已遷移後重開為空）。
pub struct Db(pub Connection, pub Vec<String>);

/// 清單名稱寫入錯誤分原因（v0.1.4）：只有 UNIQUE 約束才是名稱已存在，
/// 其他 DB 錯誤（鎖定/磁碟/表異常）原樣回報，不誤報名稱重複。
fn watchlist_name_error(e: rusqlite::Error, name: &str, action: &str) -> anyhow::Error {
    let msg = e.to_string();
    if msg.contains("UNIQUE constraint failed") {
        anyhow!("清單名稱已存在：{name}")
    } else {
        anyhow!("清單{action}失敗（資料庫錯誤）：{msg}")
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA busy_timeout=5000;
             PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS watchlist (symbol TEXT PRIMARY KEY, sort INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS drawings (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 symbol TEXT NOT NULL, kind TEXT NOT NULL,
                 points TEXT NOT NULL, color TEXT NOT NULL DEFAULT '#2962ff');
             CREATE TABLE IF NOT EXISTS alerts (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 symbol TEXT NOT NULL, direction TEXT NOT NULL, price REAL NOT NULL,
                 created_at INTEGER NOT NULL, triggered_at INTEGER, active INTEGER NOT NULL DEFAULT 1);
             CREATE TABLE IF NOT EXISTS layouts (
                 name TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS dividend_cache (
                 symbol TEXT PRIMARY KEY, json TEXT NOT NULL, fetched_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS symbol_logos (
                 symbol TEXT PRIMARY KEY, logoid TEXT, svg TEXT,
                 fetched_at INTEGER NOT NULL, error TEXT);",
        )?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS watchlists (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE,
                 sort INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS watchlist_items (
                 list_id INTEGER NOT NULL, symbol TEXT NOT NULL, sort INTEGER NOT NULL,
                 bookmark TEXT,
                 PRIMARY KEY (list_id, symbol));",
        )?;
        // v0.1.6 書籤欄位遷移：舊 DB watchlist_items 無 bookmark 欄，補欄不丟清單
        {
            let has_bookmark: i64 = conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('watchlist_items') WHERE name='bookmark'",
                [],
                |r| r.get(0),
            )?;
            if has_bookmark == 0 {
                conn.execute("ALTER TABLE watchlist_items ADD COLUMN bookmark TEXT", [])?;
            }
        }
        // v0.1.2 多份清單遷移/救回：
        // v0.1.1 以 seeded 旗標優先於舊表，v0.1.0 使用者（舊表有代號 +
        // seeded）遷移被誤判刪光、建空清單，股票全不見。改以獨立
        // watchlists_migrated_v012 旗標區分「從未遷移」與「遷移後刪光」：
        // 未遷移且舊表非空必遷移/併回（不看 seeded）；已遷移後刪光不復活。
        let migrated: i64 = conn.query_row(
            "SELECT COUNT(*) FROM settings WHERE key='watchlists_migrated_v012'",
            [],
            |r| r.get(0),
        )?;
        let seeded: i64 = conn.query_row(
            "SELECT COUNT(*) FROM settings WHERE key='watchlist_seeded'",
            [],
            |r| r.get(0),
        )?;
        let old: Vec<String> = {
            let mut stmt = conn.prepare("SELECT symbol FROM watchlist ORDER BY sort, symbol")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let list_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM watchlists", [], |r| r.get(0))?;
        let mut recovered: Vec<String> = Vec::new();
        if migrated == 0 {
            let tx = conn.unchecked_transaction()?;
            if list_count == 0 {
                tx.execute(
                    "INSERT INTO watchlists(name, sort) VALUES('預設清單', 0)",
                    [],
                )?;
                let default_id = tx.last_insert_rowid();
                let initial: Vec<String> = if !old.is_empty() {
                    // 從未遷移：舊表全部遷移（v0.1.0 使用者，seeded 不算數）
                    recovered = old.clone();
                    old.clone()
                } else if seeded != 0 {
                    Vec::new() // v0.1.0 刪光（舊表空+seeded）：不重種
                } else {
                    SEED_WATCHLIST.iter().map(|s| s.to_string()).collect()
                };
                for (i, sym) in initial.iter().enumerate() {
                    tx.execute(
                        "INSERT OR IGNORE INTO watchlist_items(list_id,symbol,sort) VALUES(?1,?2,?3)",
                        params![default_id, sym, i as i64],
                    )?;
                }
            } else if !old.is_empty() {
                // v0.1.1 DB：清單已建但舊表代號被丟下。舊表代號中不在
                // 任何清單者併入預設清單（第一份），去重；預設清單依舊表
                // 原序重排、非舊表代號接在其後保序。
                let default_id: i64 = tx.query_row(
                    "SELECT id FROM watchlists ORDER BY sort, id LIMIT 1",
                    [],
                    |r| r.get(0),
                )?;
                let existing_all: std::collections::HashSet<String> = {
                    let mut stmt = tx.prepare("SELECT symbol FROM watchlist_items")?;
                    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
                    rows.collect::<std::result::Result<_, _>>()?
                };
                recovered = old
                    .iter()
                    .filter(|s| !existing_all.contains(*s))
                    .cloned()
                    .collect();
                if !recovered.is_empty() {
                    let current_default: Vec<String> = {
                        let mut stmt = tx.prepare(
                            "SELECT symbol FROM watchlist_items WHERE list_id=?1 ORDER BY sort, symbol",
                        )?;
                        let rows =
                            stmt.query_map(params![default_id], |r| r.get::<_, String>(0))?;
                        rows.collect::<std::result::Result<_, _>>()?
                    };
                    // 舊表原序（含已在預設清單者）+ 預設清單中非舊表代號保序；
                    // 已在其他清單的舊表代號不重複併入預設清單。
                    let mut merged: Vec<String> = old
                        .iter()
                        .filter(|s| !existing_all.contains(*s) || current_default.contains(s))
                        .cloned()
                        .collect();
                    for sym in &current_default {
                        if !merged.contains(sym) {
                            merged.push(sym.clone());
                        }
                    }
                    tx.execute(
                        "DELETE FROM watchlist_items WHERE list_id=?1",
                        params![default_id],
                    )?;
                    for (i, sym) in merged.iter().enumerate() {
                        tx.execute(
                            "INSERT OR IGNORE INTO watchlist_items(list_id,symbol,sort) VALUES(?1,?2,?3)",
                            params![default_id, sym, i as i64],
                        )?;
                    }
                }
            }
            tx.execute(
                "INSERT OR IGNORE INTO settings(key,value) VALUES('watchlist_seeded','1')",
                [],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO settings(key,value) VALUES('watchlists_migrated_v012','1')",
                [],
            )?;
            tx.commit()?;
        } else if list_count == 0 {
            // 已遷移但清單表空（手動修 DB 等）：建空預設清單，不復活舊表/種子
            conn.execute(
                "INSERT INTO watchlists(name, sort) VALUES('預設清單', 0)",
                [],
            )?;
        }
        // 清單已存在時旗標缺失也補回（避免日後誤判未種過）
        conn.execute(
            "INSERT OR IGNORE INTO settings(key,value) VALUES('watchlist_seeded','1')",
            [],
        )?;
        // v0.1.6 舊全域 flags 設定（hex 色）遷移為每清單書籤：含該代號的
        // 每份清單都套用（舊行為全域同色），只填空缺不覆寫新書籤；一次性。
        {
            let done: i64 = conn.query_row(
                "SELECT COUNT(*) FROM settings WHERE key='flags_migrated_v016'",
                [],
                |r| r.get(0),
            )?;
            if done == 0 {
                if let Ok(Some(flags_json)) =
                    conn.query_row("SELECT value FROM settings WHERE key='flags'", [], |r| {
                        r.get::<_, Option<String>>(0)
                    })
                {
                    if let Ok(map) = serde_json::from_str::<
                        std::collections::BTreeMap<String, String>,
                    >(&flags_json)
                    {
                        for (symbol, hex) in map {
                            let color = match hex.to_ascii_lowercase().as_str() {
                                "#ef5350" => Some("red"),
                                "#2962ff" => Some("blue"),
                                "#26a69a" => Some("green"),
                                "#ff9800" => Some("yellow"),
                                "#ab47bc" => Some("purple"),
                                _ => None, // 灰色/未知視為無書籤
                            };
                            if let Some(color) = color {
                                conn.execute(
                                    "UPDATE watchlist_items SET bookmark=?2 \
                                     WHERE symbol=?1 AND bookmark IS NULL",
                                    params![normalize_symbol_input(&symbol), color],
                                )?;
                            }
                        }
                    }
                }
                conn.execute(
                    "INSERT OR IGNORE INTO settings(key,value) VALUES('flags_migrated_v016','1')",
                    [],
                )?;
            }
        }
        Ok(Db(conn, recovered))
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let mut stmt = self.0.prepare("SELECT value FROM settings WHERE key=?1")?;
        let mut rows = stmt.query(params![key])?;
        Ok(match rows.next()? {
            Some(r) => Some(r.get(0)?),
            None => None,
        })
    }

    pub fn finnhub_key(&self) -> Result<Option<String>> {
        self.get_setting(FINNHUB_KEY_SETTING)
    }
    /// None = 移除金鑰
    pub fn set_finnhub_key(&self, key: Option<&str>) -> Result<()> {
        match key {
            Some(k) => self.0.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
                params![FINNHUB_KEY_SETTING, k],
            )?,
            None => self
                .0
                .execute("DELETE FROM settings WHERE key=?1", params![FINNHUB_KEY_SETTING])?,
        };
        Ok(())
    }
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        // 內部旗標由程式以直接 SQL 維護，外部寫入一律拒絕
        if is_internal_setting_key(key) {
            return Err(anyhow!("設定 {key:?} 為內部旗標，不可由外部寫入"));
        }
        if key.trim().is_empty() || key.chars().count() > 64 {
            return Err(anyhow!("設定 key 須為 1-64 字元"));
        }
        if value.len() > 1_000_000 {
            return Err(anyhow!(
                "設定 value 過大（{} bytes，上限 1000000）",
                value.len()
            ));
        }
        self.0.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
            params![key, value],
        )?;
        Ok(())
    }

    fn default_list_id(&self) -> Result<i64> {
        Ok(self.0.query_row(
            "SELECT id FROM watchlists ORDER BY sort, id LIMIT 1",
            [],
            |r| r.get(0),
        )?)
    }

    fn list_symbols(&self, list_id: i64) -> Result<Vec<String>> {
        let mut stmt = self
            .0
            .prepare("SELECT symbol FROM watchlist_items WHERE list_id=?1 ORDER BY sort, symbol")?;
        let rows = stmt.query_map(params![list_id], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn watchlists(&self) -> Result<Vec<WatchlistInfo>> {
        let lists: Vec<(i64, String)> = {
            let mut stmt = self
                .0
                .prepare("SELECT id, name FROM watchlists ORDER BY sort, id")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        lists
            .into_iter()
            .map(|(id, name)| {
                Ok(WatchlistInfo {
                    symbols: self.list_symbols(id)?,
                    bookmarks: self.list_bookmarks(id)?,
                    id,
                    name,
                })
            })
            .collect()
    }

    pub fn watchlist_create(&self, name: &str) -> Result<WatchlistInfo> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return Err(anyhow!("清單名稱須為 1-40 字元"));
        }
        let count: i64 = self
            .0
            .query_row("SELECT COUNT(*) FROM watchlists", [], |r| r.get(0))?;
        if count >= 100 {
            return Err(anyhow!("Watch List 數量已達上限 100 份"));
        }
        let next: i64 =
            self.0
                .query_row("SELECT COALESCE(MAX(sort),-1)+1 FROM watchlists", [], |r| {
                    r.get(0)
                })?;
        self.0
            .execute(
                "INSERT INTO watchlists(name, sort) VALUES(?1, ?2)",
                params![name, next],
            )
            .map_err(|e| watchlist_name_error(e, name, "建立"))?;
        Ok(WatchlistInfo {
            id: self.0.last_insert_rowid(),
            name: name.to_string(),
            symbols: Vec::new(),
            bookmarks: Default::default(),
        })
    }

    pub fn watchlist_rename(&self, id: i64, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return Err(anyhow!("清單名稱須為 1-40 字元"));
        }
        let n = self
            .0
            .execute(
                "UPDATE watchlists SET name=?2 WHERE id=?1",
                params![id, name],
            )
            .map_err(|e| watchlist_name_error(e, name, "改名"))?;
        if n == 0 {
            return Err(anyhow!("找不到清單 id={id}"));
        }
        Ok(())
    }

    pub fn watchlist_delete_list(&self, id: i64) -> Result<()> {
        let count: i64 = self
            .0
            .query_row("SELECT COUNT(*) FROM watchlists", [], |r| r.get(0))?;
        if count <= 1 {
            return Err(anyhow!("至少保留一份 Watch List，不可刪除最後一份"));
        }
        let tx = self.0.unchecked_transaction()?;
        tx.execute("DELETE FROM watchlist_items WHERE list_id=?1", params![id])?;
        let n = tx.execute("DELETE FROM watchlists WHERE id=?1", params![id])?;
        if n == 0 {
            return Err(anyhow!("找不到清單 id={id}"));
        }
        tx.commit()?;
        Ok(())
    }

    pub fn watchlist_add_to(&self, list_id: i64, symbol: &str) -> Result<Vec<String>> {
        let symbol_owned = normalize_symbol_input(symbol);
        let symbol = symbol_owned.as_str();
        validate_symbol(symbol)?;
        let exists: i64 = self.0.query_row(
            "SELECT COUNT(*) FROM watchlists WHERE id=?1",
            params![list_id],
            |r| r.get(0),
        )?;
        if exists == 0 {
            return Err(anyhow!("找不到清單 id={list_id}"));
        }
        let item_count: i64 = self.0.query_row(
            "SELECT COUNT(*) FROM watchlist_items WHERE list_id=?1",
            params![list_id],
            |r| r.get(0),
        )?;
        if item_count >= 500 {
            return Err(anyhow!("單份 Watch List 代號已達上限 500 檔"));
        }
        let next: i64 = self.0.query_row(
            "SELECT COALESCE(MAX(sort),-1)+1 FROM watchlist_items WHERE list_id=?1",
            params![list_id],
            |r| r.get(0),
        )?;
        self.0.execute(
            "INSERT OR IGNORE INTO watchlist_items(list_id,symbol,sort) VALUES(?1,?2,?3)",
            params![list_id, symbol, next],
        )?;
        self.list_symbols(list_id)
    }

    pub fn watchlist_remove_from(&self, list_id: i64, symbol: &str) -> Result<Vec<String>> {
        // 與 add 一致正規化（trim+大寫），存 BRK.B 刪 brk.b 也對得上
        let symbol = normalize_symbol_input(symbol);
        self.0.execute(
            "DELETE FROM watchlist_items WHERE list_id=?1 AND symbol=?2",
            params![list_id, symbol],
        )?;
        self.list_symbols(list_id)
    }

    fn list_bookmarks(&self, list_id: i64) -> Result<std::collections::BTreeMap<String, String>> {
        let mut stmt = self.0.prepare(
            "SELECT symbol, bookmark FROM watchlist_items \
             WHERE list_id=?1 AND bookmark IS NOT NULL ORDER BY sort, symbol",
        )?;
        let rows = stmt.query_map(params![list_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// v0.1.6 設定/移除書籤（color = red/blue/green/yellow/purple/none），
    /// 每清單每代號獨立；代號不在該清單或顏色不合法即錯誤，不靜默。
    pub fn watchlist_set_bookmark(
        &self,
        list_id: i64,
        symbol: &str,
        color: &str,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        let symbol = normalize_symbol_input(symbol);
        validate_symbol(&symbol)?;
        let value: Option<&str> = if color == "none" {
            None
        } else if BOOKMARK_COLORS.contains(&color) {
            Some(color)
        } else {
            return Err(anyhow!(
                "書籤顏色只接受 red/blue/green/yellow/purple/none，收到：{color:?}"
            ));
        };
        let n = self.0.execute(
            "UPDATE watchlist_items SET bookmark=?3 WHERE list_id=?1 AND symbol=?2",
            params![list_id, symbol, value],
        )?;
        if n == 0 {
            return Err(anyhow!("代號 {symbol} 不在清單 id={list_id}，未設定書籤"));
        }
        self.list_bookmarks(list_id)
    }

    /// v0.1.6 手動重排：symbols 必須是該清單現有代號的完整排列
    /// （不多不少不重複），交易內一次更新 sort；書籤隨列保留。
    pub fn watchlist_reorder(&self, list_id: i64, symbols: &[String]) -> Result<Vec<String>> {
        let current = self.list_symbols(list_id)?;
        let normalized: Vec<String> = symbols.iter().map(|s| normalize_symbol_input(s)).collect();
        let mut a = current.clone();
        let mut b = normalized.clone();
        a.sort();
        b.sort();
        if a != b {
            return Err(anyhow!(
                "重排清單與現有代號不一致（現有 {} 檔、收到 {} 檔），未變更順序",
                current.len(),
                normalized.len()
            ));
        }
        let tx = self.0.unchecked_transaction()?;
        for (i, sym) in normalized.iter().enumerate() {
            tx.execute(
                "UPDATE watchlist_items SET sort=?3 WHERE list_id=?1 AND symbol=?2",
                params![list_id, sym, i as i64],
            )?;
        }
        tx.commit()?;
        self.list_symbols(list_id)
    }

    /// 舊版相容：預設清單
    pub fn watchlist(&self) -> Result<Vec<String>> {
        self.list_symbols(self.default_list_id()?)
    }

    pub fn watchlist_add(&self, symbol: &str) -> Result<Vec<String>> {
        self.watchlist_add_to(self.default_list_id()?, symbol)
    }

    pub fn watchlist_remove(&self, symbol: &str) -> Result<Vec<String>> {
        self.watchlist_remove_from(self.default_list_id()?, symbol)
    }

    pub fn drawings(&self, symbol: &str) -> Result<Vec<Drawing>> {
        let mut stmt = self.0.prepare(
            "SELECT id, symbol, kind, points, color FROM drawings WHERE symbol=?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![symbol], |r| {
            Ok(Drawing {
                id: r.get(0)?,
                symbol: r.get(1)?,
                kind: r.get(2)?,
                points: r.get(3)?,
                color: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn drawing_add(
        &self,
        symbol: &str,
        kind: &str,
        points: &str,
        color: &str,
    ) -> Result<Drawing> {
        let symbol_owned = normalize_symbol_input(symbol);
        let symbol = symbol_owned.as_str();
        validate_symbol(symbol)?;
        if kind.is_empty() || kind.chars().count() > 32 {
            return Err(anyhow!("畫線 kind 須為 1-32 字元"));
        }
        if points.len() > 100_000 {
            return Err(anyhow!("畫線 points 過大（上限 100000 bytes）"));
        }
        if color.is_empty() || color.chars().count() > 32 {
            return Err(anyhow!("畫線 color 須為 1-32 字元"));
        }
        self.0.execute(
            "INSERT INTO drawings(symbol,kind,points,color) VALUES(?1,?2,?3,?4)",
            params![symbol, kind, points, color],
        )?;
        Ok(Drawing {
            id: self.0.last_insert_rowid(),
            symbol: symbol.into(),
            kind: kind.into(),
            points: points.into(),
            color: color.into(),
        })
    }

    pub fn drawing_delete(&self, id: i64) -> Result<()> {
        self.0
            .execute("DELETE FROM drawings WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn drawings_clear(&self, symbol: &str) -> Result<()> {
        self.0
            .execute("DELETE FROM drawings WHERE symbol=?1", params![symbol])?;
        Ok(())
    }

    /// 復原/重做用：整組取代某代號畫線（回傳新清單）
    pub fn drawings_replace(
        &self,
        symbol: &str,
        items: &[(String, String, String)],
    ) -> Result<Vec<Drawing>> {
        let symbol_owned = normalize_symbol_input(symbol);
        let symbol = symbol_owned.as_str();
        validate_symbol(symbol)?;
        if items.len() > 500 {
            return Err(anyhow!("畫線數量過多（{}，上限 500）", items.len()));
        }
        for (kind, points, color) in items {
            if kind.is_empty()
                || kind.chars().count() > 32
                || points.len() > 100_000
                || color.is_empty()
                || color.chars().count() > 32
            {
                return Err(anyhow!(
                    "畫線項目參數超出上限（kind/color 1-32 字元、points 上限 100000 bytes）"
                ));
            }
        }
        let tx = self.0.unchecked_transaction()?;
        tx.execute("DELETE FROM drawings WHERE symbol=?1", params![symbol])?;
        for (kind, points, color) in items {
            tx.execute(
                "INSERT INTO drawings(symbol,kind,points,color) VALUES(?1,?2,?3,?4)",
                params![symbol, kind, points, color],
            )?;
        }
        tx.commit()?;
        self.drawings(symbol)
    }

    pub fn alerts(&self) -> Result<Vec<Alert>> {
        let mut stmt = self.0.prepare(
            "SELECT id,symbol,direction,price,created_at,triggered_at,active FROM alerts ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Alert {
                id: r.get(0)?,
                symbol: r.get(1)?,
                direction: r.get(2)?,
                price: r.get(3)?,
                created_at: r.get(4)?,
                triggered_at: r.get(5)?,
                active: r.get::<_, i64>(6)? != 0,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn alert_add(&self, symbol: &str, direction: &str, price: f64, now: i64) -> Result<Alert> {
        let symbol_owned = normalize_symbol_input(symbol);
        let symbol = symbol_owned.as_str();
        validate_symbol(symbol)?;
        if !price.is_finite() || price <= 0.0 {
            return Err(anyhow!("提醒價格須為正的有限數，收到：{price}"));
        }
        if direction != "above" && direction != "below" {
            return Err(anyhow!(
                "提醒方向只接受 above（上穿）或 below（下穿），收到：{direction:?}"
            ));
        }
        self.0.execute(
            "INSERT INTO alerts(symbol,direction,price,created_at) VALUES(?1,?2,?3,?4)",
            params![symbol, direction, price, now],
        )?;
        Ok(Alert {
            id: self.0.last_insert_rowid(),
            symbol: symbol.into(),
            direction: direction.into(),
            price,
            created_at: now,
            triggered_at: None,
            active: true,
        })
    }

    pub fn alert_delete(&self, id: i64) -> Result<()> {
        self.0
            .execute("DELETE FROM alerts WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn alert_trigger(&self, id: i64, now: i64) -> Result<()> {
        self.0.execute(
            "UPDATE alerts SET active=0, triggered_at=?2 WHERE id=?1",
            params![id, now],
        )?;
        Ok(())
    }

    pub fn layout_save(&self, name: &str, data: &str) -> Result<()> {
        if name.trim().is_empty() || name.chars().count() > 80 {
            return Err(anyhow!("版面名稱須為 1-80 字元"));
        }
        if data.len() > 1_000_000 {
            return Err(anyhow!("版面資料過大（上限 1000000 bytes）"));
        }
        self.0.execute(
            "INSERT INTO layouts(name,data) VALUES(?1,?2) ON CONFLICT(name) DO UPDATE SET data=?2",
            params![name, data],
        )?;
        Ok(())
    }

    pub fn layout_load(&self, name: &str) -> Result<Option<String>> {
        let mut stmt = self.0.prepare("SELECT data FROM layouts WHERE name=?1")?;
        let mut rows = stmt.query(params![name])?;
        Ok(match rows.next()? {
            Some(r) => Some(r.get(0)?),
            None => None,
        })
    }

    pub fn layout_list(&self) -> Result<Vec<String>> {
        let mut stmt = self.0.prepare("SELECT name FROM layouts ORDER BY name")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn layout_delete(&self, name: &str) -> Result<()> {
        self.0
            .execute("DELETE FROM layouts WHERE name=?1", params![name])?;
        Ok(())
    }

    pub fn dividend_get(&self, symbol: &str) -> Result<Option<(String, i64)>> {
        let mut stmt = self
            .0
            .prepare("SELECT json, fetched_at FROM dividend_cache WHERE symbol=?1")?;
        let mut rows = stmt.query(params![symbol])?;
        Ok(match rows.next()? {
            Some(r) => Some((r.get(0)?, r.get(1)?)),
            None => None,
        })
    }

    pub fn dividend_put(&self, symbol: &str, json: &str, fetched_at: i64) -> Result<()> {
        self.0.execute(
            "INSERT INTO dividend_cache(symbol,json,fetched_at) VALUES(?1,?2,?3)
             ON CONFLICT(symbol) DO UPDATE SET json=?2, fetched_at=?3",
            params![symbol, json, fetched_at],
        )?;
        Ok(())
    }

    pub fn logo_get(&self, symbol: &str) -> Result<Option<LogoCacheEntry>> {
        let mut stmt = self
            .0
            .prepare("SELECT logoid, svg, fetched_at, error FROM symbol_logos WHERE symbol=?1")?;
        let mut rows = stmt.query(params![symbol])?;
        Ok(match rows.next()? {
            Some(r) => Some(LogoCacheEntry {
                logoid: r.get(0)?,
                svg: r.get(1)?,
                fetched_at: r.get(2)?,
                error: r.get(3)?,
            }),
            None => None,
        })
    }

    pub fn logo_put(
        &self,
        symbol: &str,
        logoid: Option<&str>,
        svg: Option<&str>,
        fetched_at: i64,
        error: Option<&str>,
    ) -> Result<()> {
        self.0.execute(
            "INSERT INTO symbol_logos(symbol,logoid,svg,fetched_at,error) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(symbol) DO UPDATE SET logoid=?2, svg=?3, fetched_at=?4, error=?5",
            params![symbol, logoid, svg, fetched_at, error],
        )?;
        Ok(())
    }
}
