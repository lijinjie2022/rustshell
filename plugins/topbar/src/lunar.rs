//! The Chinese lunar calendar and its festivals, for the calendar flyout in Chinese (#183).
//!
//! Nothing is tabulated: the new moons and the solar terms are computed from Meeus' low-precision series
//! (*Astronomical Algorithms*, ch. 25 and 49), which put them within about a minute of the true instant — far finer than
//! the day the calendar asks about. The rules are the ones the calendar has followed since 1645: months begin on the day
//! of the new moon in China Standard Time, the month holding the December solstice is month 11, and when the year between
//! two such months holds thirteen new moons the first month without a 中气 (a solar term at a multiple of 30°) is the
//! leap one, taking its predecessor's number.
//!
//! The unit tests at the bottom pin this against published dates: the Spring Festival of 2021–2030, the mid-autumn
//! festival of 2024–2026, the leap months of 2020–2033 (including 2033's leap 11th, the case that breaks simpler
//! implementations) and the Qingming day of 2024–2027.

const CST: f64 = 8.0 / 24.0; // China Standard Time: the calendar's day boundary, UTC+8

fn rad(d: f64) -> f64 { d.to_radians() }

/// Julian day number of a Gregorian date.
pub fn jdn(y: i32, m: u32, d: u32) -> i32 {
    let a = (14 - m as i32) / 12;
    let y2 = y + 4800 - a;
    let m2 = m as i32 + 12 * a - 3;
    d as i32 + (153 * m2 + 2) / 5 + 365 * y2 + y2 / 4 - y2 / 100 + y2 / 400 - 32045
}

/// The Gregorian date of a Julian day number.
pub fn ymd(n: i32) -> (i32, u32, u32) {
    let a = n + 32044;
    let b = (4 * a + 3) / 146097;
    let c = a - 146097 * b / 4;
    let d = (4 * c + 3) / 1461;
    let e = c - 1461 * d / 4;
    let m = (5 * e + 2) / 153;
    (100 * b + d - 4800 + m / 10, (m + 3 - 12 * (m / 10)) as u32, (e - (153 * m + 2) / 5 + 1) as u32)
}

/// TT − UT in seconds (Espenak & Meeus' fits). The calendar only needs it to place an instant on a day: a minute either
/// way changes nothing outside the rare new moon that falls within a minute of midnight.
fn delta_t(y: f64) -> f64 {
    if (2005.0..2050.0).contains(&y) {
        let t = y - 2000.0;
        62.92 + 0.32217 * t + 0.005589 * t * t
    } else if (1986.0..2005.0).contains(&y) {
        let t = y - 2000.0;
        63.86 + 0.3345 * t - 0.060374 * t * t + 0.0017275 * t * t * t + 0.000651814 * t.powi(4) + 0.00002373599 * t.powi(5)
    } else if (2050.0..2150.0).contains(&y) {
        -20.0 + 32.0 * ((y - 1820.0) / 100.0).powi(2)
    } else {
        70.0
    }
}

/// The instant of new moon number `k` (new moon of January 2000 is k = 0), as a Julian day in TT.
fn new_moon(k: f64) -> f64 {
    let t = k / 1236.85;
    let (t2, t3, t4) = (t * t, t * t * t, t * t * t * t);
    let mut jde = 2451550.09766 + 29.530588861 * k + 0.00015437 * t2 - 0.000000150 * t3 + 0.00000000073 * t4;
    let e = 1.0 - 0.002516 * t - 0.0000074 * t2;
    let m = rad(2.5534 + 29.10535670 * k - 0.0000014 * t2 - 0.00000011 * t3); // the Sun's mean anomaly
    let mp = rad(201.5643 + 385.81693528 * k + 0.0107582 * t2 + 0.00001238 * t3 - 0.000000058 * t4); // the Moon's
    let f = rad(160.7108 + 390.67050284 * k - 0.0016118 * t2 - 0.00000227 * t3 + 0.000000011 * t4); // its latitude
    let om = rad(124.7746 - 1.56375588 * k + 0.0020672 * t2 + 0.00000215 * t3); // its node
    jde += -0.40720 * mp.sin()
        + 0.17241 * e * m.sin()
        + 0.01608 * (2.0 * mp).sin()
        + 0.01039 * (2.0 * f).sin()
        + 0.00739 * e * (mp - m).sin()
        - 0.00514 * e * (mp + m).sin()
        + 0.00208 * e * e * (2.0 * m).sin()
        - 0.00111 * (mp - 2.0 * f).sin()
        - 0.00057 * (mp + 2.0 * f).sin()
        + 0.00056 * e * (2.0 * mp + m).sin()
        - 0.00042 * (3.0 * mp).sin()
        + 0.00042 * e * (m + 2.0 * f).sin()
        + 0.00038 * e * (m - 2.0 * f).sin()
        - 0.00024 * e * (2.0 * mp - m).sin()
        - 0.00017 * om.sin()
        - 0.00007 * (mp + 2.0 * m).sin()
        + 0.00004 * (2.0 * mp - 2.0 * f).sin()
        + 0.00004 * (3.0 * m).sin()
        + 0.00003 * (mp + m - 2.0 * f).sin()
        + 0.00003 * (2.0 * mp + 2.0 * f).sin()
        - 0.00003 * (mp + m + 2.0 * f).sin()
        + 0.00003 * (mp - m + 2.0 * f).sin()
        - 0.00002 * (mp - m - 2.0 * f).sin()
        - 0.00002 * (3.0 * mp + m).sin()
        + 0.00002 * (4.0 * mp).sin();
    // the planets' pull (Meeus 49.A's second table)
    let args = [
        299.77 + 0.107408 * k - 0.009173 * t2, 251.88 + 0.016321 * k, 251.83 + 26.651886 * k, 349.42 + 36.412478 * k,
        84.66 + 18.206239 * k, 141.74 + 53.303771 * k, 207.14 + 2.453732 * k, 154.84 + 7.306860 * k,
        34.52 + 27.261239 * k, 207.19 + 0.121824 * k, 291.34 + 1.844379 * k, 161.72 + 24.198154 * k,
        239.56 + 25.513099 * k, 331.55 + 3.592518 * k,
    ];
    let coef = [0.000325, 0.000165, 0.000164, 0.000126, 0.000110, 0.000062, 0.000060, 0.000056, 0.000047, 0.000042, 0.000040, 0.000037, 0.000035, 0.000023];
    for (a, c) in args.iter().zip(coef) {
        jde += c * rad(*a).sin();
    }
    jde
}

/// The Sun's apparent geocentric longitude, in degrees.
fn sun_longitude(jde: f64) -> f64 {
    let t = (jde - 2451545.0) / 36525.0;
    let l0 = 280.46646 + 36000.76983 * t + 0.0003032 * t * t;
    let m = rad(357.52911 + 35999.05029 * t - 0.0001537 * t * t);
    let c = (1.914602 - 0.004817 * t - 0.000014 * t * t) * m.sin() + (0.019993 - 0.000101 * t) * (2.0 * m).sin() + 0.000289 * (3.0 * m).sin();
    let om = rad(125.04 - 1934.136 * t);
    (l0 + c - 0.00569 - 0.00478 * om.sin()).rem_euclid(360.0)
}

/// `target` minus the longitude, folded into ±180°: the sign is which side of the term an instant is on.
fn off(target: f64, jde: f64) -> f64 {
    (sun_longitude(jde) - target + 180.0).rem_euclid(360.0) - 180.0
}

/// The instant in `year` at which the Sun's apparent longitude passes `deg` (0 = the March equinox, 15 = Qingming,
/// 270 = the December solstice), as a Julian day in TT.
fn term(year: i32, deg: f64) -> f64 {
    let start = jdn(year, 1, 1) as f64 - 1.0; // 0h UT of 31 December of `year - 1`
    let mut lo = start;
    let mut lo_off = off(deg, lo);
    let mut hi = start;
    while hi < start + 400.0 {
        hi += 2.0;
        let hi_off = off(deg, hi);
        if lo_off < 0.0 && hi_off >= 0.0 {
            let (mut a, mut b) = (lo, hi);
            for _ in 0..40 {
                let mid = (a + b) / 2.0;
                if off(deg, mid) < 0.0 { a = mid } else { b = mid }
            }
            return (a + b) / 2.0;
        }
        lo = hi;
        lo_off = hi_off;
    }
    lo
}

/// The China Standard Time day that holds an instant given in TT: a Julian day number, as `jdn` returns.
fn day_of(jde: f64) -> i32 {
    let y = 2000.0 + (jde - 2451545.0) / 365.25;
    (jde - delta_t(y) / 86400.0 + CST + 0.5).floor() as i32
}

/// One month of the calendar: its first day, its number and whether it is the leap one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Month {
    pub start: i32,
    pub num: u8,
    pub leap: bool,
}

/// The month `k`'s first day (new moons are numbered from January 2000's).
fn moon_day(k: f64) -> i32 { day_of(new_moon(k)) }

/// The new moon index whose month holds `day`.
fn moon_index(day: i32) -> f64 {
    let mut k = ((day as f64 - 2451550.09766) / 29.530588861).round();
    while moon_day(k) > day { k -= 1.0; }
    while moon_day(k + 1.0) <= day { k += 1.0; }
    k
}

/// The day the month holding the December solstice of `y` begins: month 11 of that solar year.
pub fn month11(y: i32) -> i32 {
    moon_day(moon_index(day_of(term(y, 270.0))))
}

/// The months from month 11 of `y` up to (not including) month 11 of `y + 1`: twelve, or thirteen with a leap month.
pub fn sui(y: i32) -> Vec<Month> {
    let k0 = moon_index(month11(y));
    let k1 = moon_index(month11(y + 1));
    let n = (k1 - k0) as usize;
    // the 中气 of the span: every 30° of longitude, from the one before the first month to the one after the last
    let mut zhongqi = Vec::new();
    for yy in y..=(y + 1) {
        for i in 0..12 {
            zhongqi.push(day_of(term(yy, i as f64 * 30.0)));
        }
    }
    zhongqi.sort_unstable();
    // the first month after month 11 with no 中气 in it is the leap one (1645 rule; 2033's leap 11th comes out of this
    // too, since month 11 itself always holds the solstice)
    let has = |j: usize| {
        let (a, b) = (moon_day(k0 + j as f64), moon_day(k0 + j as f64 + 1.0));
        zhongqi.iter().any(|&t| t >= a && t < b)
    };
    let leap_at = if n == 13 { (1..n).find(|&j| !has(j)) } else { None };
    let mut out = Vec::with_capacity(n);
    let mut num = 11u8;
    for j in 0..n {
        let leap = leap_at == Some(j);
        // the leap month repeats the number of the month before it (which is `num` once that one has moved on)
        let shown = if leap { if num == 1 { 12 } else { num - 1 } } else { num };
        out.push(Month { start: moon_day(k0 + j as f64), num: shown, leap });
        if !leap { num = if num == 12 { 1 } else { num + 1 }; }
    }
    out
}

/// A lunar date.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub leap: bool,
}

thread_local! {
    // the spars of the last few years asked about: a paint walks forty-two days of one month
    static SUIS: std::cell::RefCell<Vec<(i32, std::rc::Rc<Vec<Month>>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn sui_cached(y: i32) -> std::rc::Rc<Vec<Month>> {
    SUIS.with(|c| {
        let mut v = c.borrow_mut();
        if let Some((_, m)) = v.iter().find(|(k, _)| *k == y) { return m.clone(); }
        let m = std::rc::Rc::new(sui(y));
        v.push((y, m.clone()));
        if v.len() > 4 { v.remove(0); }
        m
    })
}

/// The lunar date of a Gregorian one.
pub fn date(y: i32, m: u32, d: u32) -> Date { date_of_jdn(jdn(y, m, d)) }

pub fn date_of_jdn(jd: i32) -> Date {
    let (gy, _, _) = ymd(jd);
    // the solar year whose December solstice opens the span holding this day: December's own month is the later one
    let mut block = sui_cached(gy - 1);
    if jd >= block[0].start {
        let next = sui_cached(gy);
        if jd >= next[0].start { block = next; } // a December day after the solstice
    }
    let year_of = |b: &[Month]| b.iter().find(|m| m.num == 1).map_or(0, |m| ymd(m.start).0);
    let mut cur = block[0];
    for m in block.iter() {
        if m.start <= jd { cur = *m; } else { break; }
    }
    let mut ly = year_of(&block);
    if cur.num >= 11 { ly -= 1; } // month 11 and 12 of a span belong to the lunar year that opens in it
    Date { year: ly, month: cur.num, day: (jd - cur.start + 1) as u8, leap: cur.leap }
}

/// 正月 … 腊月.
pub fn month_name(m: u8) -> &'static str {
    match m {
        1 => "正月", 2 => "二月", 3 => "三月", 4 => "四月", 5 => "五月", 6 => "六月",
        7 => "七月", 8 => "八月", 9 => "九月", 10 => "十月", 11 => "冬月", _ => "腊月",
    }
}

/// 初一 … 三十.
pub fn day_name(d: u8) -> String {
    const ONE: [&str; 10] = ["一", "二", "三", "四", "五", "六", "七", "八", "九", "十"];
    match d {
        1..=10 => format!("初{}", ONE[d as usize - 1]),
        11..=19 => format!("十{}", ONE[d as usize - 11]),
        20 => "二十".to_string(),
        21..=29 => format!("廿{}", ONE[d as usize - 21]),
        _ => "三十".to_string(),
    }
}

/// The Qingming day of `y` (a solar term, not a lunar one: 15° of the Sun's longitude). Kept, since a paint asks for it
/// once a day of April.
pub fn qingming(y: i32) -> u32 {
    thread_local! { static QM: std::cell::Cell<(i32, u32)> = const { std::cell::Cell::new((0, 0)) }; }
    let c = QM.with(|c| c.get());
    if c.0 == y && c.1 != 0 { return c.1; }
    let d = ymd(day_of(term(y, 15.0))).2;
    QM.with(|c| c.set((y, d)));
    d
}

/// What the month grid prints under day `d` of `y-m`, and whether it is a festival: the festival when there is one, the
/// lunar month on its first day, else the lunar day.
pub fn cell(y: i32, m: u32, d: u32) -> (String, bool) {
    let ld = date(y, m, d);
    if let Some(f) = festival(y, m, d, ld) { return (f.to_string(), true); }
    if ld.day == 1 { return (format!("{}{}", if ld.leap { "闰" } else { "" }, month_name(ld.month)), false); }
    (day_name(ld.day), false)
}

/// The text alone (`cell`'s first half).
pub fn cell_text(y: i32, m: u32, d: u32) -> String { cell(y, m, d).0 }

/// The festival on a Gregorian day, if any: the solar ones, then 清明, then the lunar ones (and 除夕, which is the day
/// before the first day of the first month, whatever number that month's last day has).
pub fn festival(y: i32, m: u32, d: u32, ld: Date) -> Option<&'static str> {
    // the solar ones: fixed days
    let solar = match (m, d) {
        (1, 1) => Some("元旦"),
        (2, 14) => Some("情人节"),
        (3, 8) => Some("妇女节"),
        (3, 12) => Some("植树节"),
        (4, 1) => Some("愚人节"),
        (5, 1) => Some("劳动节"),
        (5, 4) => Some("青年节"),
        (6, 1) => Some("儿童节"),
        (7, 1) => Some("建党节"),
        (8, 1) => Some("建军节"),
        (9, 10) => Some("教师节"),
        (10, 1) => Some("国庆节"),
        (12, 24) => Some("平安夜"),
        (12, 25) => Some("圣诞节"),
        _ => None,
    };
    if solar.is_some() { return solar; }
    if m == 4 && d == qingming(y) { return Some("清明"); }
    if ld.leap { return None; } // a leap month has no festivals: they follow the true month
    // the lunar ones
    let lunar = match (ld.month, ld.day) {
        (1, 1) => Some("春节"),
        (1, 15) => Some("元宵节"),
        (2, 2) => Some("龙头节"),
        (5, 5) => Some("端午节"),
        (7, 7) => Some("七夕"),
        (7, 15) => Some("中元节"),
        (8, 15) => Some("中秋节"),
        (9, 9) => Some("重阳节"),
        (12, 8) => Some("腊八节"),
        (12, 23) => Some("小年"),
        _ => None,
    };
    if lunar.is_some() { return lunar; }
    // 除夕: tomorrow is the first day of the first month (the last month has 29 or 30 days, and its number says nothing
    // about which)
    let next = date_of_jdn(jdn(y, m, d) + 1);
    if next.month == 1 && next.day == 1 && !next.leap { return Some("除夕"); }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lunar(y: i32, m: u32, d: u32) -> (i32, u8, u8, bool) {
        let l = date(y, m, d);
        (l.year, l.month, l.day, l.leap)
    }

    #[test]
    fn julian_days_round_trip() {
        assert_eq!(jdn(2000, 1, 1), 2451545);
        assert_eq!(jdn(2026, 12, 23), jdn(2026, 12, 23));
        for n in [2451545, 2460000, 2461000, 2462000] {
            let (y, m, d) = ymd(n);
            assert_eq!(jdn(y, m, d), n);
        }
        assert_eq!(ymd(jdn(2026, 12, 23)), (2026, 12, 23));
    }

    #[test]
    fn spring_festival() {
        // 正月初一, published dates
        for (y, m, d) in [(2021, 2, 12), (2022, 2, 1), (2023, 1, 22), (2024, 2, 10), (2025, 1, 29), (2026, 2, 17), (2027, 2, 6), (2028, 1, 26), (2029, 2, 13), (2030, 2, 3)] {
            assert_eq!(lunar(y, m, d), (y, 1, 1, false), "{y}-{m}-{d}");
            // the day before is the last day of the twelfth month, and 除夕
            let eve = date(y, m, d - 1);
            assert_eq!((eve.month, eve.leap), (12, false), "{y}-{m}-{d} eve");
            assert!(eve.day == 29 || eve.day == 30, "{y}-{m}-{d} eve day {}", eve.day);
        }
    }

    #[test]
    fn mid_autumn_and_dragon_boat() {
        assert_eq!(lunar(2024, 9, 17), (2024, 8, 15, false));
        assert_eq!(lunar(2025, 10, 6), (2025, 8, 15, false));
        assert_eq!(lunar(2026, 9, 25), (2026, 8, 15, false));
        assert_eq!(lunar(2024, 6, 10), (2024, 5, 5, false));
        assert_eq!(lunar(2025, 5, 31), (2025, 5, 5, false));
        assert_eq!(lunar(2026, 6, 19), (2026, 5, 5, false));
    }

    #[test]
    fn leap_months() {
        // the leap month inside the span December `y - 1` … December `y`: the leap month of that calendar year
        let leap = |y: i32| sui(y - 1).into_iter().find(|m| m.leap).map(|m| m.num);
        assert_eq!(leap(2020), Some(4));
        assert_eq!(leap(2023), Some(2));
        assert_eq!(leap(2025), Some(6));
        assert_eq!(leap(2028), Some(5));
        assert_eq!(leap(2031), Some(3));
        // 2033's leap eleventh month is the case that breaks simpler implementations: it starts in December 2033, in
        // the span whose month 11 opens 2033-11-22
        let l = sui(2033).into_iter().find(|m| m.leap).expect("2033's leap month");
        assert_eq!((l.num, l.leap), (11, true));
        assert_eq!(ymd(l.start), (2033, 12, 22));
        // a year with no leap month: twelve
        assert_eq!(sui(2026).len(), 12);
        assert_eq!(sui(2024).len(), 13); // the span holding 2025's leap sixth month
    }

    #[test]
    fn qingming_days() {
        assert_eq!(qingming(2024), 4);
        assert_eq!(qingming(2025), 4);
        assert_eq!(qingming(2026), 5);
        assert_eq!(qingming(2027), 5);
    }

    #[test]
    fn cell_text_and_festivals() {
        assert_eq!(cell_text(2026, 1, 1), "元旦");
        assert_eq!(cell_text(2026, 2, 17), "春节");
        assert_eq!(cell_text(2026, 2, 16), "除夕");
        assert_eq!(cell_text(2026, 9, 25), "中秋节");
        assert_eq!(cell_text(2026, 4, 5), "清明");
        assert_eq!(cell_text(2026, 10, 1), "国庆节");
        // an ordinary day prints its lunar day, the first day of a lunar month prints the month
        assert_eq!(cell_text(2026, 12, 23), day_name(date(2026, 12, 23).day));
        assert_eq!(day_name(1), "初一");
        assert_eq!(day_name(10), "初十");
        assert_eq!(day_name(15), "十五");
        assert_eq!(day_name(20), "二十");
        assert_eq!(day_name(23), "廿三");
        assert_eq!(day_name(30), "三十");
    }
}

