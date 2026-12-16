//! time_now and date_calc. Wall-clock day adds keep the local time across DST.
//! A gap (a local time that never happened) is normalised the way zoneinfo does:
//! attach the pre-transition offset, then project back into the zone.
use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone, Timelike,
    Utc,
};
use chrono_tz::{OffsetComponents, OffsetName, Tz};
use serde_json::{Value, json};
use std::str::FromStr;

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MAX_SPAN_DAYS: i64 = 200 * 366;

pub fn run(action: &str, v: &Value) -> Result<Value, String> {
    match action {
        "time_now" => time_now(v),
        "date_calc" => date_calc(v),
        _ => Err("unknown native action".into()),
    }
}

fn zone(name: &str) -> Result<Tz, String> {
    let key = name.trim();
    if key.is_empty() || matches!(key.to_ascii_uppercase().as_str(), "UTC" | "Z" | "GMT") {
        return Ok(chrono_tz::UTC);
    }
    Tz::from_str(key).map_err(|_| {
        let hint: Vec<&str> = chrono_tz::TZ_VARIANTS
            .iter()
            .map(|z| z.name())
            .filter(|n| n.to_ascii_lowercase().contains(&key.to_ascii_lowercase()))
            .take(5)
            .collect();
        let more = if hint.is_empty() {
            String::new()
        } else {
            format!("; did you mean {}?", hint.join(", "))
        };
        format!("unknown time zone {key:?} (use an IANA name like Asia/Yangon){more}")
    })
}

fn describe(moment: DateTime<Tz>) -> Value {
    let off = moment.offset().fix().local_minus_utc();
    let sign = if off >= 0 { '+' } else { '-' };
    let abs = off.unsigned_abs();
    let hh = abs / 3600;
    let mm = (abs % 3600) / 60;
    let iso = moment.format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let dst = moment.offset().dst_offset() != Duration::zero();
    let weekday = moment.weekday().num_days_from_monday() as usize;
    json!({
        "iso": iso,
        "date": moment.format("%Y-%m-%d").to_string(),
        "time": moment.format("%H:%M:%S").to_string(),
        "timezone": if moment.timezone() == chrono_tz::UTC { "UTC" } else { moment.timezone().name() },
        "abbreviation": moment.offset().abbreviation(),
        "utc_offset": format!("{sign}{hh:02}:{mm:02}"),
        "dst": dst,
        "weekday": WEEKDAYS[weekday],
        "iso_week": moment.iso_week().week(),
        "iso_year": moment.iso_week().year(),
        "day_of_year": moment.ordinal(),
        "quarter": (moment.month() - 1) / 3 + 1,
        "unix": moment.timestamp(),
    })
}

fn current(v: &Value) -> DateTime<Utc> {
    v.get("now")
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(Utc::now)
}

fn time_now(v: &Value) -> Result<Value, String> {
    let now = current(v);
    let names = names(v.get("timezones"));
    if names.len() > 50 {
        return Ok(json!({"error": "at most 50 time zones per call"}));
    }
    let mut zones = Vec::new();
    for name in &names {
        let tz = match zone(name) {
            Ok(tz) => tz,
            Err(error) => return Ok(json!({"error": error})),
        };
        zones.push(describe(now.with_timezone(&tz)));
    }
    let text = zones
        .iter()
        .filter_map(Value::as_object)
        .map(|z| {
            format!(
                "{}: {} {} {} ({}, UTC{})",
                z["timezone"].as_str().unwrap_or(""),
                z["weekday"].as_str().unwrap_or(""),
                z["date"].as_str().unwrap_or(""),
                z["time"].as_str().unwrap_or(""),
                z["abbreviation"].as_str().unwrap_or(""),
                z["utc_offset"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    Ok(json!({
        "utc": now.format("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
        "unix": now.timestamp(),
        "zones": zones,
        "text": text,
        "error": null,
    }))
}

fn names(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => vec!["UTC".into()],
    }
}

fn from_wall(naive: NaiveDateTime, tz: Tz) -> DateTime<Tz> {
    let attached = match tz.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => dt,
        chrono::LocalResult::Ambiguous(first, _) => first,
        chrono::LocalResult::None => {
            let mut probe = naive;
            let mut offset = chrono::FixedOffset::east_opt(0).expect("zero offset");
            for _ in 0..24 * 60 {
                probe -= Duration::minutes(1);
                if let chrono::LocalResult::Single(dt) | chrono::LocalResult::Ambiguous(dt, _) =
                    tz.from_local_datetime(&probe)
                {
                    offset = dt.offset().fix();
                    break;
                }
            }
            naive
                .and_local_timezone(offset)
                .earliest()
                .map(|dt| dt.with_timezone(&tz))
                .unwrap_or_else(|| tz.from_utc_datetime(&naive))
        }
    };
    attached.with_timezone(&Utc).with_timezone(&tz)
}

fn parse_moment(value: Option<&str>, tz: Tz, now: DateTime<Utc>) -> Result<DateTime<Tz>, String> {
    let text = value.unwrap_or("now").trim();
    let low = text.to_ascii_lowercase();
    let base = now.with_timezone(&tz);
    if low == "now" {
        return Ok(base);
    }
    let midnight = base
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .ok_or("cannot read time")?;
    let shift = match low.as_str() {
        "today" => Some(0),
        "tomorrow" => Some(1),
        "yesterday" => Some(-1),
        _ => None,
    };
    if let Some(days) = shift {
        return Ok(from_wall(midnight + Duration::days(days), tz));
    }
    let digits = low.trim_start_matches('-');
    if digits.chars().all(|c| c.is_ascii_digit()) && digits.len() >= 9 {
        let stamp: i64 = low.parse().map_err(|_| "bad timestamp".to_string())?;
        return Utc
            .timestamp_opt(stamp, 0)
            .single()
            .map(|d| d.with_timezone(&tz))
            .ok_or_else(|| bad_time(value));
    }
    parse_iso(text)
        .map(|parsed| match parsed {
            Parsed::Naive(naive) => from_wall(naive, tz),
            Parsed::Aware(dt) => dt.with_timezone(&tz),
        })
        .ok_or_else(|| bad_time(value))
}

fn bad_time(value: Option<&str>) -> String {
    format!(
        "cannot read {}; use ISO 8601 like 2026-03-31 or 2026-03-31T14:30, a unix timestamp, or now / today / tomorrow / yesterday",
        value.unwrap_or("")
    )
}

enum Parsed {
    Naive(NaiveDateTime),
    Aware(DateTime<Utc>),
}

fn parse_iso(text: &str) -> Option<Parsed> {
    let text = if let Some(stripped) = text.strip_suffix('Z') {
        format!("{stripped}+00:00")
    } else {
        text.to_string()
    };
    if let Ok(dt) = DateTime::parse_from_rfc3339(&text) {
        return Some(Parsed::Aware(dt.with_timezone(&Utc)));
    }
    if let Ok(dt) = DateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M:%S%.f%:z") {
        return Some(Parsed::Aware(dt.with_timezone(&Utc)));
    }
    if let Ok(dt) = DateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M%:z") {
        return Some(Parsed::Aware(dt.with_timezone(&Utc)));
    }
    let naive = NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M:%S"))
        .or_else(|_| NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M"))
        .ok();
    if let Some(naive) = naive {
        return Some(Parsed::Naive(naive));
    }
    NaiveDate::parse_from_str(&text, "%Y-%m-%d")
        .ok()
        .map(|d| Parsed::Naive(d.and_time(NaiveTime::from_hms_opt(0, 0, 0).expect("midnight"))))
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    next.and_then(|d| d.pred_opt())
        .map(|d| d.day())
        .unwrap_or(28)
}

fn add_months(moment: DateTime<Tz>, months: i32) -> Result<DateTime<Tz>, String> {
    let index = moment.year() * 12 + moment.month() as i32 - 1 + months;
    let year = index.div_euclid(12);
    let month = index.rem_euclid(12) + 1;
    if !(1..=9999).contains(&year) {
        return Err("result is outside years 1..9999".into());
    }
    let day = moment.day().min(days_in_month(year, month as u32));
    let naive = NaiveDate::from_ymd_opt(year, month as u32, day)
        .and_then(|d| d.and_hms_opt(moment.hour(), moment.minute(), moment.second()))
        .ok_or("result is outside years 1..9999")?;
    Ok(from_wall(naive, moment.timezone()))
}

fn weekend(value: Option<&Value>) -> Result<Vec<usize>, String> {
    let Some(items) = value.and_then(Value::as_array) else {
        return Ok(vec![5, 6]);
    };
    let mut out = Vec::new();
    for day in items {
        let name = day.as_str().unwrap_or("").trim().to_ascii_lowercase();
        let hit = WEEKDAYS.iter().position(|w| {
            w.to_ascii_lowercase()
                .starts_with(&name.chars().take(3).collect::<String>())
        });
        let Some(idx) = hit else {
            return Err(format!("unknown weekday {day}"));
        };
        out.push(idx);
    }
    Ok(out)
}

fn holidays(value: Option<&Value>) -> Result<Vec<NaiveDate>, String> {
    let mut out = Vec::new();
    for item in value.and_then(Value::as_array).into_iter().flatten() {
        let text = item.as_str().unwrap_or("");
        let day = text.chars().take(10).collect::<String>();
        match NaiveDate::parse_from_str(&day, "%Y-%m-%d") {
            Ok(date) => out.push(date),
            Err(_) => return Err(format!("holiday {text:?} is not an ISO date")),
        }
    }
    Ok(out)
}

fn is_business(day: NaiveDate, weekend: &[usize], holidays: &[NaiveDate]) -> bool {
    let idx = day.weekday().num_days_from_monday() as usize;
    !weekend.contains(&idx) && !holidays.contains(&day)
}

fn add_business(
    moment: DateTime<Tz>,
    count: i64,
    weekend: &[usize],
    holidays: &[NaiveDate],
) -> Result<DateTime<Tz>, String> {
    if weekend.len() >= 7 {
        return Err("weekend covers every day".into());
    }
    let step = if count >= 0 { 1 } else { -1 };
    let mut remaining = count.unsigned_abs();
    let mut current = moment;
    let mut guard = 0i64;
    while remaining > 0 {
        let naive = current.naive_local() + Duration::days(step);
        current = from_wall(naive, current.timezone());
        if is_business(current.date_naive(), weekend, holidays) {
            remaining -= 1;
        }
        guard += 1;
        if guard > MAX_SPAN_DAYS {
            return Err("business-day span too large".into());
        }
    }
    Ok(current)
}

fn count_business(
    a: NaiveDate,
    b: NaiveDate,
    weekend: &[usize],
    holidays: &[NaiveDate],
) -> Result<i64, String> {
    let span = (b - a).num_days();
    if span.abs() > MAX_SPAN_DAYS {
        return Err("span too large".into());
    }
    let (lo, hi, sign) = if a <= b { (a, b, 1) } else { (b, a, -1) };
    let days = (hi - lo).num_days();
    let full = days / 7;
    let rest = days % 7;
    let mut count = full * (7 - weekend.len() as i64);
    for i in 0..rest {
        let day = lo + Duration::days(full * 7 + i);
        if !weekend.contains(&(day.weekday().num_days_from_monday() as usize)) {
            count += 1;
        }
    }
    count -= holidays
        .iter()
        .filter(|h| {
            **h >= lo
                && **h < hi
                && !weekend.contains(&(h.weekday().num_days_from_monday() as usize))
        })
        .count() as i64;
    Ok(sign * count)
}

fn calendar_diff(mut a: DateTime<Tz>, mut b: DateTime<Tz>) -> Result<Value, String> {
    let mut sign = 1;
    if b < a {
        std::mem::swap(&mut a, &mut b);
        sign = -1;
    }
    let mut months = (b.year() - a.year()) * 12 + b.month() as i32 - a.month() as i32;
    if add_months(a, months)? > b {
        months -= 1;
    }
    let anchor = add_months(a, months)?;
    let rest = b - anchor;
    let years = months.div_euclid(12);
    let months = months.rem_euclid(12);
    Ok(json!({
        "years": sign * years,
        "months": sign * months,
        "days": sign * rest.num_days() as i32,
        "hours": sign * (rest.num_seconds().rem_euclid(86_400) / 3600) as i32,
        "minutes": sign * ((rest.num_seconds().rem_euclid(86_400) % 3600) / 60) as i32,
    }))
}

fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn date_calc(v: &Value) -> Result<Value, String> {
    let now = current(v);
    let tz = match zone(v.get("timezone").and_then(Value::as_str).unwrap_or("UTC")) {
        Ok(tz) => tz,
        Err(error) => return Ok(json!({"error": error})),
    };
    let op = v
        .get("operation")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let moment = match parse_moment(v.get("date").and_then(Value::as_str), tz, now) {
        Ok(moment) => moment,
        Err(error) => return Ok(json!({"error": error})),
    };
    let hol = match holidays(v.get("holidays")) {
        Ok(h) => h,
        Err(error) => return Ok(json!({"error": error})),
    };
    let wk = match weekend(v.get("weekend")) {
        Ok(w) => w,
        Err(error) => return Ok(json!({"error": error})),
    };
    if op == "info" {
        let mut info = describe(moment);
        let day = moment.date_naive();
        let month_end = days_in_month(day.year(), day.month());
        let start = day - Duration::days(day.weekday().num_days_from_monday() as i64);
        info["is_leap_year"] = json!(leap(day.year()));
        info["days_in_month"] = json!(month_end);
        info["week_start"] = json!(start.format("%Y-%m-%d").to_string());
        info["week_end"] = json!((start + Duration::days(6)).format("%Y-%m-%d").to_string());
        info["month_start"] = json!(format!("{:04}-{:02}-01", day.year(), day.month()));
        info["month_end"] = json!(format!(
            "{:04}-{:02}-{month_end:02}",
            day.year(),
            day.month()
        ));
        info["is_business_day"] = json!(is_business(day, &wk, &hol));
        let text = format!(
            "{} {}",
            info["weekday"].as_str().unwrap_or(""),
            info["iso"].as_str().unwrap_or("")
        );
        return Ok(json!({"operation": op, "result": info, "text": text, "error": null}));
    }
    if op == "add" {
        let mut result = moment;
        let years = num(v, "years") as i32;
        let months = num(v, "months") as i32;
        if years != 0 || months != 0 {
            result = match add_months(result, years * 12 + months) {
                Ok(result) => result,
                Err(error) => return Ok(json!({"error": error})),
            };
        }
        let weeks = num(v, "weeks");
        let days = num(v, "days");
        if weeks != 0.0 || days != 0.0 {
            let whole = (weeks * 7.0 + days).round() as i64;
            result = from_wall(result.naive_local() + Duration::days(whole), tz);
        }
        let seconds = num(v, "hours") * 3600.0 + num(v, "minutes") * 60.0 + num(v, "seconds");
        if seconds != 0.0 {
            result = (result.with_timezone(&Utc) + Duration::seconds(seconds.round() as i64))
                .with_timezone(&tz);
        }
        let business = num(v, "business_days") as i64;
        if business != 0 {
            result = match add_business(result, business, &wk, &hol) {
                Ok(result) => result,
                Err(error) => return Ok(json!({"error": error})),
            };
        }
        let out = describe(result);
        let text = format!(
            "{} {}",
            out["weekday"].as_str().unwrap_or(""),
            out["iso"].as_str().unwrap_or("")
        );
        return Ok(json!({
            "operation": op,
            "start": moment.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            "result": out,
            "text": text,
            "error": null,
        }));
    }
    if op == "diff" {
        let other = v.get("other").and_then(Value::as_str);
        if other.unwrap_or("").is_empty() {
            return Ok(json!({"error": "diff needs other (the second date)"}));
        }
        let end = match parse_moment(other, tz, now) {
            Ok(end) => end,
            Err(error) => return Ok(json!({"error": error})),
        };
        let delta = end - moment;
        let parts = match calendar_diff(moment, end) {
            Ok(parts) => parts,
            Err(error) => return Ok(json!({"error": error})),
        };
        let total = delta.num_seconds();
        let calendar_days = (end.date_naive() - moment.date_naive()).num_days();
        let business = match count_business(moment.date_naive(), end.date_naive(), &wk, &hol) {
            Ok(n) => n,
            Err(error) => return Ok(json!({"error": error})),
        };
        let result = json!({
            "start": moment.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            "end": end.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            "total_seconds": total,
            "total_hours": (total as f64 / 3600.0 * 100.0).round() / 100.0,
            "total_days": (total as f64 / 86400.0 * 10000.0).round() / 10000.0,
            "calendar_days": calendar_days,
            "weeks": (calendar_days as f64 / 7.0 * 100.0).round() / 100.0,
            "business_days": business,
            "calendar": parts,
        });
        let text = format!(
            "{}y {}m {}d {}h; {} calendar days, {} business days",
            parts["years"], parts["months"], parts["days"], parts["hours"], calendar_days, business
        );
        return Ok(json!({"operation": op, "result": result, "text": text, "error": null}));
    }
    if op == "convert" {
        let dest = names(v.get("to_timezones"));
        if dest.is_empty() || (dest.len() == 1 && dest[0].is_empty()) {
            return Ok(json!({"error": "convert needs to_timezones"}));
        }
        if dest.len() > 50 {
            return Ok(json!({"error": "at most 50 time zones per call"}));
        }
        let mut zones = Vec::new();
        for name in dest {
            let tz = match zone(&name) {
                Ok(tz) => tz,
                Err(error) => return Ok(json!({"error": error})),
            };
            zones.push(describe(moment.with_timezone(&tz)));
        }
        let text = zones
            .iter()
            .map(|z| {
                format!(
                    "{}: {} {} {}",
                    z["timezone"].as_str().unwrap_or(""),
                    z["date"].as_str().unwrap_or(""),
                    z["time"].as_str().unwrap_or(""),
                    z["abbreviation"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        return Ok(
            json!({"operation": op, "source": describe(moment), "result": zones, "text": text, "error": null}),
        );
    }
    Ok(json!({"error": "operation must be info, add, diff or convert"}))
}

fn leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}
