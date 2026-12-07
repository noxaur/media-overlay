import Foundation
import simd

/// Where you are, without asking for location permission:
/// the system time zone's reference city from /usr/share/zoneinfo/zone.tab.
struct Place {
    var latitude: Double
    var longitude: Double
    var name: String

    static func fromTimeZone(_ tz: TimeZone = .current) -> Place {
        let id = tz.identifier
        if let text = try? String(contentsOfFile: "/usr/share/zoneinfo/zone.tab", encoding: .utf8) {
            for line in text.split(separator: "\n") where !line.hasPrefix("#") {
                let cols = line.split(separator: "\t")
                guard cols.count >= 3, cols[2] == id, let (lat, lon) = parseISO6709(String(cols[1])) else { continue }
                let city = id.split(separator: "/").last.map { $0.replacingOccurrences(of: "_", with: " ") } ?? id
                return Place(latitude: lat, longitude: lon, name: city)
            }
        }
        // Fallback: longitude from UTC offset, a temperate latitude.
        return Place(latitude: 45, longitude: Double(tz.secondsFromGMT()) / 3600 * 15, name: id)
    }

    /// "+5955+01045" → (59.9167, 10.75); also handles seconds ("+404251-0740023").
    private static func parseISO6709(_ s: String) -> (Double, Double)? {
        let chars = Array(s)
        guard let split = chars.indices.dropFirst().first(where: { chars[$0] == "+" || chars[$0] == "-" }) else { return nil }
        func parse(_ part: [Character], degDigits: Int) -> Double? {
            guard let sign = part.first else { return nil }
            let digits = String(part.dropFirst())
            guard digits.count >= degDigits + 2 else { return nil }
            let d = Double(digits.prefix(degDigits)) ?? 0
            let m = Double(digits.dropFirst(degDigits).prefix(2)) ?? 0
            let sec = digits.count > degDigits + 2 ? Double(digits.dropFirst(degDigits + 2).prefix(2)) ?? 0 : 0
            let v = d + m / 60 + sec / 3600
            return sign == "-" ? -v : v
        }
        guard let lat = parse(Array(chars[..<split]), degDigits: 2),
              let lon = parse(Array(chars[split...]), degDigits: 3) else { return nil }
        return (lat, lon)
    }
}

/// Low-precision sun and moon positions (after NOAA / suncalc). Plenty for lighting a CD.
enum Sky {
    private static let rad = Double.pi / 180
    private static let obliquity = 23.4397 * rad

    static func days(_ date: Date) -> Double { date.timeIntervalSince1970 / 86400 + 2440587.5 - 2451545 }

    private static func siderealTime(_ d: Double, _ lw: Double) -> Double { rad * (280.16 + 360.9856235 * d) - lw }

    private static func horizontal(ra: Double, dec: Double, d: Double, lat: Double, lon: Double) -> (az: Double, alt: Double) {
        let lw = -lon * rad, phi = lat * rad
        let H = siderealTime(d, lw) - ra
        let alt = asin(sin(phi) * sin(dec) + cos(phi) * cos(dec) * cos(H))
        // suncalc azimuth is measured from south, westward; convert to from-north, clockwise.
        let azS = atan2(sin(H), cos(H) * sin(phi) - tan(dec) * cos(phi))
        return (azS + .pi, alt)
    }

    private static func sunCoords(_ d: Double) -> (ra: Double, dec: Double, lng: Double) {
        let M = rad * (357.5291 + 0.98560028 * d)
        let C = rad * (1.9148 * sin(M) + 0.02 * sin(2 * M) + 0.0003 * sin(3 * M))
        let L = M + C + rad * 102.9372 + .pi
        let ra = atan2(sin(L) * cos(obliquity), cos(L))
        let dec = asin(sin(obliquity) * sin(L))
        return (ra, dec, L)
    }

    private static func moonCoords(_ d: Double) -> (ra: Double, dec: Double, dist: Double) {
        let L = rad * (218.316 + 13.176396 * d)
        let M = rad * (134.963 + 13.064993 * d)
        let F = rad * (93.272 + 13.229350 * d)
        let l = L + rad * 6.289 * sin(M)
        let b = rad * 5.128 * sin(F)
        let dist = 385001 - 20905 * cos(M)
        let ra = atan2(sin(l) * cos(obliquity) - tan(b) * sin(obliquity), cos(l))
        let dec = asin(sin(b) * cos(obliquity) + cos(b) * sin(obliquity) * sin(l))
        return (ra, dec, dist)
    }

    static func sun(_ date: Date, _ p: Place) -> (az: Double, alt: Double) {
        let d = days(date)
        let c = sunCoords(d)
        return horizontal(ra: c.ra, dec: c.dec, d: d, lat: p.latitude, lon: p.longitude)
    }

    static func moon(_ date: Date, _ p: Place) -> (az: Double, alt: Double) {
        let d = days(date)
        let c = moonCoords(d)
        return horizontal(ra: c.ra, dec: c.dec, d: d, lat: p.latitude, lon: p.longitude)
    }

    /// Illuminated fraction of the moon, 0 (new) ... 1 (full).
    static func moonIllumination(_ date: Date) -> Double {
        let d = days(date)
        let s = sunCoords(d), m = moonCoords(d)
        let sdist = 149_598_000.0
        let phi = acos(sin(s.dec) * sin(m.dec) + cos(s.dec) * cos(m.dec) * cos(s.ra - m.ra))
        let inc = atan2(sdist * sin(phi), m.dist - sdist * cos(phi))
        return (1 + cos(inc)) / 2
    }
}

/// What lights the disc right now. Screen space: x right, y up, z out of the screen toward you.
struct Lighting {
    var direction = SIMD3<Double>(0.3, 0.6, 0.75)
    var color = SIMD3<Double>(1, 0.97, 0.92)
    var intensity = 0.8
    var ambient = 0.4
    /// 1 = full daylight, 0 = night.
    var day = 1.0
    var label = ""

    static func at(_ date: Date, place: Place) -> Lighting {
        let sun = Sky.sun(date, place)
        let moon = Sky.moon(date, place)
        let illum = Sky.moonIllumination(date)
        let sunAlt = sun.alt * 180 / .pi
        let moonAlt = moon.alt * 180 / .pi

        // Imagine sitting with your back to the equator-side sky, looking at the screen:
        // the midday sun lights the disc from behind you, it rises on one side and sets on the other.
        let facing = place.latitude >= 0 ? 0.0 : Double.pi
        func vector(_ az: Double, _ alt: Double) -> SIMD3<Double> {
            let rel = az - facing
            return simd_normalize(SIMD3(sin(rel) * cos(alt), sin(alt), -cos(rel) * cos(alt)))
        }

        let day = smoothstep(-7, 3, sunAlt)
        let warmth = smoothstep(-2, 28, sunAlt)
        let horizonColor = SIMD3<Double>(1.0, 0.52, 0.30)
        let twilightColor = SIMD3<Double>(0.92, 0.55, 0.62)
        let noonColor = SIMD3<Double>(1.0, 0.97, 0.93)
        let sunColor = sunAlt < 0 ? mix(twilightColor, horizonColor, smoothstep(-7, 0, sunAlt)) : mix(horizonColor, noonColor, warmth)
        let sunIntensity = 0.45 + 0.55 * smoothstep(-3, 35, sunAlt)
        // Keep the sun direction above the horizon a touch so dawn light still grazes the disc.
        let sunDir = vector(sun.az, max(sun.alt, 2 * .pi / 180))

        let moonUp = smoothstep(-3, 8, moonAlt)
        let moonColor = SIMD3<Double>(0.62, 0.74, 1.0)
        let skyGlowDir = simd_normalize(SIMD3<Double>(0, 1, 0.8))
        let nightDir = moonUp > 0.05 ? simd_normalize(mix(skyGlowDir, vector(moon.az, max(moon.alt, 0.05)), moonUp)) : skyGlowDir
        let nightIntensity = 0.10 + 0.40 * illum * moonUp
        let nightColor = mix(SIMD3<Double>(0.45, 0.52, 0.78), moonColor, moonUp)

        var l = Lighting()
        l.day = day
        l.direction = simd_normalize(mix(nightDir, sunDir, day))
        l.color = mix(nightColor, sunColor, day)
        l.intensity = mix(nightIntensity, sunIntensity, day)
        l.ambient = mix(0.36, 0.42, day)

        let fmt = { (v: Double) in String(format: "%.0f°", v) }
        if day > 0.5 {
            l.label = "Sun \(fmt(sunAlt)) above horizon, azimuth \(fmt(sun.az * 180 / .pi))"
        } else if moonUp > 0.3 {
            l.label = "Moon \(fmt(moonAlt)) up, \(Int(illum * 100))% lit"
        } else {
            l.label = "Night sky (sun \(fmt(sunAlt)))"
        }
        return l
    }
}

func smoothstep(_ a: Double, _ b: Double, _ x: Double) -> Double {
    let t = max(0, min(1, (x - a) / (b - a)))
    return t * t * (3 - 2 * t)
}

func mix(_ a: SIMD3<Double>, _ b: SIMD3<Double>, _ t: Double) -> SIMD3<Double> { a + (b - a) * t }
func mix(_ a: Double, _ b: Double, _ t: Double) -> Double { a + (b - a) * t }
