//! 美東時間（America/New_York）換算，含美國 DST 規則，不依賴外部 tz 資料庫。
//!
//! DST 規則（2007 年起現行制）：
//! - 3 月第二個週日 02:00 本地時間起 EDT（UTC-4），該刻 UTC 為 07:00。
//! - 11 月第一個週日 02:00 本地時間起 EST（UTC-5），該刻 UTC 為 06:00。
//!
//! 歷史資料（2007 年以前 DST 規則不同）不保證正確；本程式資料範圍
//! 最長 1mo max，但美東換算只用於盤中/日線樞軸與 VWAP 切日，皆為近年資料。

/// EDT 偏移（秒）
pub const EDT_OFFSET: i64 = -4 * 3600;
/// EST 偏移（秒）
pub const EST_OFFSET: i64 = -5 * 3600;

const DAY: i64 = 86_400;

/// civil 日期 → 自 1970-01-01 起的天數（Howard Hinnant 演算法）
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64; // Mar=0 .. Feb=11
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 自 1970-01-01 起的天數 → (年, 月, 日)
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153; // Mar=0 .. Feb=11
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 天數 → 星期幾（0=週日 .. 6=週六；1970-01-01 為週四）
pub fn weekday_from_days(days: i64) -> u32 {
    (days + 4).rem_euclid(7) as u32
}

/// 該日所屬週的週一（天數）
pub fn week_start_days(days: i64) -> i64 {
    days - (weekday_from_days(days) as i64 + 6) % 7
}

/// 某年某月第 n 個週日（n 從 1 起）的日期天數
fn nth_sunday(year: i64, month: u32, n: u32) -> i64 {
    let first = days_from_civil(year, month, 1);
    let wd = weekday_from_days(first) as i64; // 0=Sun
    let first_sunday = first + (7 - wd) % 7;
    first_sunday + 7 * (n as i64 - 1)
}

/// 該年 DST 起訖的 UTC unix 秒：(開始, 結束)
fn dst_bounds_utc(year: i64) -> (i64, i64) {
    // 3 月第二個週日 02:00 EST = 07:00 UTC
    let start = nth_sunday(year, 3, 2) * DAY + 7 * 3600;
    // 11 月第一個週日 02:00 EDT = 06:00 UTC
    let end = nth_sunday(year, 11, 1) * DAY + 6 * 3600;
    (start, end)
}

/// unix 秒當下美東偏移（EDT -4h / EST -5h）
pub fn offset_at(unix: i64) -> i64 {
    // 以 UTC 年份判斷即可：DST 起訖都在年中，不跨年界
    let (year, _, _) = civil_from_days(unix.div_euclid(DAY));
    let (start, end) = dst_bounds_utc(year);
    if unix >= start && unix < end {
        EDT_OFFSET
    } else {
        EST_OFFSET
    }
}

/// 美東當地日期時間
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EasternDateTime {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 自 1970-01-01 起的當地日期天數（比較日期先後用）
    pub days: i64,
    /// 當地當日秒數（0..86400）
    pub secs_of_day: i64,
    /// 0=週日 .. 6=週六
    pub weekday: u32,
    /// 當下偏移秒（-14400 EDT / -18000 EST）
    pub offset: i64,
}

impl EasternDateTime {
    pub fn date_string(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
    pub fn is_edt(&self) -> bool {
        self.offset == EDT_OFFSET
    }
}

/// unix 秒 → 美東當地時間
pub fn to_eastern(unix: i64) -> EasternDateTime {
    let offset = offset_at(unix);
    let local = unix + offset;
    let days = local.div_euclid(DAY);
    let secs_of_day = local.rem_euclid(DAY);
    let (year, month, day) = civil_from_days(days);
    EasternDateTime {
        year,
        month,
        day,
        hour: (secs_of_day / 3600) as u32,
        minute: ((secs_of_day % 3600) / 60) as u32,
        second: (secs_of_day % 60) as u32,
        days,
        secs_of_day,
        weekday: weekday_from_days(days),
        offset,
    }
}

/// 美東當地日期天數 + 當日秒數 → unix 秒。
/// 秋季回撥重複的一小時（01:00-02:00）取第一次（EDT）；
/// 春季跳過的一小時（02:00-03:00）不存在，退回以 EST 換算（結果當地時間為 03:xx EDT）。
pub fn eastern_to_unix(days: i64, secs_of_day: i64) -> i64 {
    for offset in [EDT_OFFSET, EST_OFFSET] {
        let unix = days * DAY + secs_of_day - offset;
        let back = to_eastern(unix);
        if back.days == days && back.secs_of_day == secs_of_day {
            return unix;
        }
    }
    // 春季不存在的當地時間
    days * DAY + secs_of_day - EST_OFFSET
}

/// 美東日期字串（YYYY-MM-DD）
pub fn eastern_date_string(unix: i64) -> String {
    to_eastern(unix).date_string()
}

/* ---------- NYSE 行事曆（規則推算，涵蓋任意年份） ----------
 * 假日：元旦、MLK（1 月第 3 週一）、總統日（2 月第 3 週一）、耶穌受難日
 * （復活節前週五）、陣亡將士紀念日（5 月最後週一）、六月節 6/19
 * （2022 年起）、獨立日 7/4、勞動節（9 月第 1 週一）、感恩節
 * （11 月第 4 週四）、聖誕節 12/25。
 * 固定日期假日落在週六改週五休、週日改週一休；例外：元旦落在週六
 * 不補休（12/31 照常交易，NYSE Rule 7.2 年末例外）。
 * 提早收盤 13:00 ET：感恩節次日、12/24（週一至週四時）、7/3
 * （7/4 為週二至週五時）；其餘年份該日為全日或假日，不另補提早收盤。
 * 限制：特殊休市（國喪、天災、交易所公告）無法由規則預知；
 * 歷史年份規則變更（如六月節 2022 前、MLK 1998 前）僅六月節有年份守衛，
 * 本程式資料範圍為近年，足夠涵蓋。
 */

/// 某年某月第 n 個指定星期幾（weekday 0=週日..6=週六）的日期天數
fn nth_weekday(year: i64, month: u32, weekday: u32, n: u32) -> i64 {
    let first = days_from_civil(year, month, 1);
    let wd = weekday_from_days(first);
    let delta = (weekday + 7 - wd) % 7;
    first + delta as i64 + 7 * (n as i64 - 1)
}

/// 某年某月最後一個指定星期幾的日期天數
fn last_weekday(year: i64, month: u32, weekday: u32) -> i64 {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let last = days_from_civil(ny, nm, 1) - 1;
    let wd = weekday_from_days(last);
    last - ((wd + 7 - weekday) % 7) as i64
}

/// 西方復活節日期天數（Anonymous Gregorian computus）
fn easter_sunday(year: i64) -> i64 {
    let a = year.rem_euclid(19);
    let b = year.div_euclid(100);
    let c = year.rem_euclid(100);
    let d = b.div_euclid(4);
    let e = b.rem_euclid(4);
    let f = (b + 8).div_euclid(25);
    let g = (b - f + 1).div_euclid(3);
    let h = (19 * a + b - d - g + 15).rem_euclid(30);
    let i = c.div_euclid(4);
    let k = c.rem_euclid(4);
    let l = (32 + 2 * e + 2 * i - h - k).rem_euclid(7);
    let m = (a + 11 * h + 22 * l).div_euclid(451);
    let month = (h + l - 7 * m + 114).div_euclid(31) as u32; // 3 或 4
    let day = ((h + l - 7 * m + 114).rem_euclid(31) + 1) as u32;
    days_from_civil(year, month, day)
}

/// 固定日期假日的實際休市日（週六→週五、週日→週一）
fn observed(year: i64, month: u32, day: u32) -> i64 {
    let d = days_from_civil(year, month, day);
    match weekday_from_days(d) {
        6 => d - 1,
        0 => d + 1,
        _ => d,
    }
}

/// 該美東日期天數是否 NYSE 假日（回傳假日名）
pub fn nyse_holiday(days: i64) -> Option<&'static str> {
    let (year, _, _) = civil_from_days(days);
    // 元旦：週六不補休（無休市日），週日改週一
    let new_year = days_from_civil(year, 1, 1);
    let new_year_observed = match weekday_from_days(new_year) {
        6 => None,
        0 => Some(new_year + 1),
        _ => Some(new_year),
    };
    let holidays: [(Option<i64>, &'static str); 10] = [
        (new_year_observed, "New Year's Day"),
        (
            Some(nth_weekday(year, 1, 1, 3)),
            "Martin Luther King Jr. Day",
        ),
        (Some(nth_weekday(year, 2, 1, 3)), "Washington's Birthday"),
        (Some(easter_sunday(year) - 2), "Good Friday"),
        (Some(last_weekday(year, 5, 1)), "Memorial Day"),
        (
            (year >= 2022).then(|| observed(year, 6, 19)),
            "Juneteenth National Independence Day",
        ),
        (Some(observed(year, 7, 4)), "Independence Day"),
        (Some(nth_weekday(year, 9, 1, 1)), "Labor Day"),
        (Some(nth_weekday(year, 11, 4, 4)), "Thanksgiving Day"),
        (Some(observed(year, 12, 25)), "Christmas Day"),
    ];
    holidays
        .iter()
        .find(|(d, _)| *d == Some(days))
        .map(|(_, name)| *name)
}

/// 該美東日期天數是否提早收盤日（13:00 ET 收盤）
pub fn nyse_early_close(days: i64) -> bool {
    let (year, month, day) = civil_from_days(days);
    if nyse_holiday(days).is_some() {
        return false;
    }
    // 感恩節次日（11 月第 4 週四 + 1，必為週五）
    if days == nth_weekday(year, 11, 4, 4) + 1 {
        return true;
    }
    // 聖誕夜：12/24 為週一至週四（週五時 12/25 週六、12/24 為補休假日，已排除）
    if month == 12 && day == 24 && (1..=4).contains(&weekday_from_days(days)) {
        return true;
    }
    // 7/3：7/4 為週二至週五（7/4 週六時 7/3 為補休假日、週一時 7/3 為週日，皆無提早收盤）
    if month == 7 && day == 3 {
        let jul4_wd = weekday_from_days(days_from_civil(year, 7, 4));
        if (2..=5).contains(&jul4_wd) {
            return true;
        }
    }
    false
}

/// 該美東日期天數的正規盤收盤當日秒數；週末/假日回 None（非交易日）。
pub fn regular_session_close_secs(days: i64) -> Option<i64> {
    let wd = weekday_from_days(days);
    if wd == 0 || wd == 6 || nyse_holiday(days).is_some() {
        return None;
    }
    Some(if nyse_early_close(days) {
        13 * 3600
    } else {
        16 * 3600
    })
}
