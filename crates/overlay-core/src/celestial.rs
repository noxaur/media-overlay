use std::f64::consts::PI;

use crate::math::{smoothstep, v3, Vec3};

/// Where you are, without asking for location permission:
/// the system time zone's reference city from /usr/share/zoneinfo/zone.tab.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub latitude: f64,
    pub longitude: f64,
    pub name: String,
}

impl Place {
    pub fn from_time_zone() -> Place {
        Place::for_zone(&time_zone_id(), utc_offset_seconds())
    }

    pub fn for_zone(id: &str, offset_seconds: i64) -> Place {
        if let Ok(text) = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab") {
            if let Some(p) = Place::from_zone_tab(&text, id) {
                return p;
            }
        }
        // Fallback: longitude from UTC offset, a temperate latitude.
        Place { latitude: 45.0, longitude: offset_seconds as f64 / 3600.0 * 15.0, name: id.to_string() }
    }

    pub fn from_zone_tab(text: &str, id: &str) -> Option<Place> {
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 3 || cols[2] != id {
                continue;
            }
            let Some((lat, lon)) = parse_iso6709(cols[1]) else { continue };
            let city = id.rsplit('/').next().unwrap_or(id).replace('_', " ");
            return Some(Place { latitude: lat, longitude: lon, name: city });
        }
        None
    }
}

/// "+5955+01045" → (59.9167, 10.75); also handles seconds ("+404251-0740023").
pub fn parse_iso6709(s: &str) -> Option<(f64, f64)> {
    let chars: Vec<char> = s.chars().collect();
    let split = (1..chars.len()).find(|&i| chars[i] == '+' || chars[i] == '-')?;
    fn parse(part: &[char], deg_digits: usize) -> Option<f64> {
        let sign = *part.first()?;
        let digits: String = part[1..].iter().collect();
        if digits.len() < deg_digits + 2 {
            return None;
        }
        let d: f64 = digits[..deg_digits].parse().unwrap_or(0.0);
        let m: f64 = digits[deg_digits..deg_digits + 2].parse().unwrap_or(0.0);
        let sec: f64 = if digits.len() > deg_digits + 2 {
            digits[deg_digits + 2..(deg_digits + 4).min(digits.len())].parse().unwrap_or(0.0)
        } else {
            0.0
        };
        let v = d + m / 60.0 + sec / 3600.0;
        Some(if sign == '-' { -v } else { v })
    }
    Some((parse(&chars[..split], 2)?, parse(&chars[split..], 3)?))
}

/// The system time zone's identifier ("Europe/Oslo"): $TZ, else where /etc/localtime points.
pub fn time_zone_id() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':');
        if tz.contains('/') {
            return tz.to_string();
        }
    }
    if let Ok(target) = std::fs::read_link("/etc/localtime") {
        let s = target.to_string_lossy();
        if let Some(i) = s.find("zoneinfo/") {
            return s[i + "zoneinfo/".len()..].to_string();
        }
    }
    if let Ok(s) = std::fs::read_to_string("/etc/timezone") {
        return s.trim().to_string();
    }
    "UTC".to_string()
}

/// Seconds east of UTC right now.
pub fn utc_offset_seconds() -> i64 {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

/// Low-precision sun and moon positions (after NOAA / suncalc). Plenty for lighting a CD.
pub mod sky {
    use super::PI;

    const RAD: f64 = PI / 180.0;
    const OBLIQUITY: f64 = 23.4397 * RAD;

    /// Days since J2000 for a time in seconds since 1970.
    pub fn days(epoch: f64) -> f64 {
        epoch / 86400.0 + 2440587.5 - 2451545.0
    }

    fn sidereal_time(d: f64, lw: f64) -> f64 {
        RAD * (280.16 + 360.9856235 * d) - lw
    }

    fn horizontal(ra: f64, dec: f64, d: f64, lat: f64, lon: f64) -> (f64, f64) {
        let lw = -lon * RAD;
        let phi = lat * RAD;
        let h = sidereal_time(d, lw) - ra;
        let alt = (phi.sin() * dec.sin() + phi.cos() * dec.cos() * h.cos()).asin();
        // suncalc azimuth is measured from south, westward; convert to from-north, clockwise.
        let az_s = h.sin().atan2(h.cos() * phi.sin() - dec.tan() * phi.cos());
        (az_s + PI, alt)
    }

    fn sun_coords(d: f64) -> (f64, f64, f64) {
        let m = RAD * (357.5291 + 0.98560028 * d);
        let c = RAD * (1.9148 * m.sin() + 0.02 * (2.0 * m).sin() + 0.0003 * (3.0 * m).sin());
        let l = m + c + RAD * 102.9372 + PI;
        let ra = (l.sin() * OBLIQUITY.cos()).atan2(l.cos());
        let dec = (OBLIQUITY.sin() * l.sin()).asin();
        (ra, dec, l)
    }

    fn moon_coords(d: f64) -> (f64, f64, f64) {
        let l0 = RAD * (218.316 + 13.176396 * d);
        let m = RAD * (134.963 + 13.064993 * d);
        let f = RAD * (93.272 + 13.229350 * d);
        let l = l0 + RAD * 6.289 * m.sin();
        let b = RAD * 5.128 * f.sin();
        let dist = 385001.0 - 20905.0 * m.cos();
        let ra = (l.sin() * OBLIQUITY.cos() - b.tan() * OBLIQUITY.sin()).atan2(l.cos());
        let dec = (b.sin() * OBLIQUITY.cos() + b.cos() * OBLIQUITY.sin() * l.sin()).asin();
        (ra, dec, dist)
    }

    /// (azimuth from north, clockwise; altitude), radians.
    pub fn sun(epoch: f64, lat: f64, lon: f64) -> (f64, f64) {
        let d = days(epoch);
        let (ra, dec, _) = sun_coords(d);
        horizontal(ra, dec, d, lat, lon)
    }

    pub fn moon(epoch: f64, lat: f64, lon: f64) -> (f64, f64) {
        let d = days(epoch);
        let (ra, dec, _) = moon_coords(d);
        horizontal(ra, dec, d, lat, lon)
    }

    /// Illuminated fraction of the moon, 0 (new) ... 1 (full).
    pub fn moon_illumination(epoch: f64) -> f64 {
        let d = days(epoch);
        let (s_ra, s_dec, _) = sun_coords(d);
        let (m_ra, m_dec, m_dist) = moon_coords(d);
        let sdist = 149_598_000.0;
        let phi = (s_dec.sin() * m_dec.sin() + s_dec.cos() * m_dec.cos() * (s_ra - m_ra).cos()).acos();
        let inc = (sdist * phi.sin()).atan2(m_dist - sdist * phi.cos());
        (1.0 + inc.cos()) / 2.0
    }
}

/// What lights the disc right now. Screen space: x right, y up, z out of the screen toward you.
#[derive(Clone, Debug, PartialEq)]
pub struct Lighting {
    pub direction: Vec3,
    pub color: Vec3,
    pub intensity: f64,
    pub ambient: f64,
    /// 1 = full daylight, 0 = night.
    pub day: f64,
    pub label: String,
}

impl Default for Lighting {
    fn default() -> Self {
        Lighting {
            direction: v3(0.3, 0.6, 0.75),
            color: v3(1.0, 0.97, 0.92),
            intensity: 0.8,
            ambient: 0.4,
            day: 1.0,
            label: String::new(),
        }
    }
}

impl Lighting {
    /// The light at `epoch` (seconds since 1970) in `place`.
    pub fn at(epoch: f64, place: &Place) -> Lighting {
        let (sun_az, sun_alt_r) = sky::sun(epoch, place.latitude, place.longitude);
        let (moon_az, moon_alt_r) = sky::moon(epoch, place.latitude, place.longitude);
        let illum = sky::moon_illumination(epoch);
        let sun_alt = sun_alt_r * 180.0 / PI;
        let moon_alt = moon_alt_r * 180.0 / PI;

        // Imagine sitting with your back to the equator-side sky, looking at the screen:
        // the midday sun lights the disc from behind you, it rises on one side and sets on the other.
        let facing = if place.latitude >= 0.0 { 0.0 } else { PI };
        let vector = |az: f64, alt: f64| {
            let rel = az - facing;
            v3(rel.sin() * alt.cos(), alt.sin(), -rel.cos() * alt.cos()).normalized()
        };

        let day = smoothstep(-7.0, 3.0, sun_alt);
        let warmth = smoothstep(-2.0, 28.0, sun_alt);
        let horizon_color = v3(1.0, 0.52, 0.30);
        let twilight_color = v3(0.92, 0.55, 0.62);
        let noon_color = v3(1.0, 0.97, 0.93);
        let sun_color = if sun_alt < 0.0 {
            twilight_color.mix(horizon_color, smoothstep(-7.0, 0.0, sun_alt))
        } else {
            horizon_color.mix(noon_color, warmth)
        };
        let sun_intensity = 0.45 + 0.55 * smoothstep(-3.0, 35.0, sun_alt);
        // Keep the sun direction above the horizon a touch so dawn light still grazes the disc.
        let sun_dir = vector(sun_az, sun_alt_r.max(2.0 * PI / 180.0));

        let moon_up = smoothstep(-3.0, 8.0, moon_alt);
        let moon_color = v3(0.62, 0.74, 1.0);
        let sky_glow_dir = v3(0.0, 1.0, 0.8).normalized();
        let night_dir = if moon_up > 0.05 {
            sky_glow_dir.mix(vector(moon_az, moon_alt_r.max(0.05)), moon_up).normalized()
        } else {
            sky_glow_dir
        };
        let night_intensity = 0.10 + 0.40 * illum * moon_up;
        let night_color = v3(0.45, 0.52, 0.78).mix(moon_color, moon_up);

        let fmt = |v: f64| format!("{:.0}°", v);
        let label = if day > 0.5 {
            format!("Sun {} above horizon, azimuth {}", fmt(sun_alt), fmt(sun_az * 180.0 / PI))
        } else if moon_up > 0.3 {
            format!("Moon {} up, {}% lit", fmt(moon_alt), (illum * 100.0) as i64)
        } else {
            format!("Night sky (sun {})", fmt(sun_alt))
        };

        Lighting {
            day,
            direction: night_dir.mix(sun_dir, day).normalized(),
            color: night_color.mix(sun_color, day),
            intensity: crate::math::mix(night_intensity, sun_intensity, day),
            ambient: crate::math::mix(0.36, 0.42, day),
            label,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iso6709() {
        let (lat, lon) = parse_iso6709("+5955+01045").unwrap();
        assert!((lat - 59.9167).abs() < 1e-3 && (lon - 10.75).abs() < 1e-9);
        let (lat, lon) = parse_iso6709("+404251-0740023").unwrap();
        assert!((lat - 40.714166).abs() < 1e-4 && (lon + 74.006388).abs() < 1e-4);
    }

    #[test]
    fn finds_city_in_zone_tab() {
        let tab = "# comment\nNO\t+5955+01045\tEurope/Oslo\nUS\t+404251-0740023\tAmerica/New_York\tEastern\n";
        let p = Place::from_zone_tab(tab, "America/New_York").unwrap();
        assert_eq!(p.name, "New York");
    }

    #[test]
    fn noon_in_oslo_is_day_and_midnight_is_night() {
        let oslo = Place { latitude: 59.9, longitude: 10.75, name: "Oslo".into() };
        // 2024-06-21 11:00 UTC and 23:30 UTC.
        let noon = Lighting::at(1718967600.0, &oslo);
        assert!(noon.day > 0.99, "{noon:?}");
        let winter_midnight = Lighting::at(1703201400.0, &oslo); // 2023-12-21 23:30 UTC
        assert!(winter_midnight.day < 0.01);
    }
}
