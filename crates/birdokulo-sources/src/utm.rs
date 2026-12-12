// SPDX-License-Identifier: AGPL-3.0-or-later
//! UTM (ETRS89, GRS80 ellipsoid – EPSG:25832, 25833) to WGS 84 latitude and longitude. ETRS89 and WGS 84 differ by
//! well under a metre, which a geocoder may ignore. The series of Snyder, *Map Projections – A Working Manual* (1987),
//! eq. 8-12 to 8-18; accurate to millimetres within a zone.

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_222_101;
const K0: f64 = 0.9996;

/// Latitude and longitude in degrees of an easting and northing (metres) in a UTM zone of the northern hemisphere.
pub fn to_wgs84(zone: u8, easting: f64, northing: f64) -> (f64, f64) {
    let e2 = F * (2.0 - F);
    let ep2 = e2 / (1.0 - e2);
    let x = easting - 500_000.0;
    let m = northing / K0;
    let mu = m / (A * (1.0 - e2 / 4.0 - 3.0 * e2 * e2 / 64.0 - 5.0 * e2 * e2 * e2 / 256.0));
    let e1 = (1.0 - (1.0 - e2).sqrt()) / (1.0 + (1.0 - e2).sqrt());
    let phi1 = mu
        + (3.0 * e1 / 2.0 - 27.0 * e1.powi(3) / 32.0) * (2.0 * mu).sin()
        + (21.0 * e1 * e1 / 16.0 - 55.0 * e1.powi(4) / 32.0) * (4.0 * mu).sin()
        + (151.0 * e1.powi(3) / 96.0) * (6.0 * mu).sin()
        + (1097.0 * e1.powi(4) / 512.0) * (8.0 * mu).sin();
    let (sin, cos, tan) = (phi1.sin(), phi1.cos(), phi1.tan());
    let n1 = A / (1.0 - e2 * sin * sin).sqrt();
    let t1 = tan * tan;
    let c1 = ep2 * cos * cos;
    let r1 = A * (1.0 - e2) / (1.0 - e2 * sin * sin).powf(1.5);
    let d = x / (n1 * K0);
    let lat = phi1
        - (n1 * tan / r1)
            * (d * d / 2.0 - (5.0 + 3.0 * t1 + 10.0 * c1 - 4.0 * c1 * c1 - 9.0 * ep2) * d.powi(4) / 24.0
                + (61.0 + 90.0 * t1 + 298.0 * c1 + 45.0 * t1 * t1 - 252.0 * ep2 - 3.0 * c1 * c1) * d.powi(6) / 720.0);
    let lon0 = (f64::from(zone) * 6.0 - 183.0).to_radians();
    let lon = lon0
        + (d - (1.0 + 2.0 * t1 + c1) * d.powi(3) / 6.0
            + (5.0 - 2.0 * c1 + 28.0 * t1 - 3.0 * c1 * c1 + 8.0 * ep2 + 24.0 * t1 * t1) * d.powi(5) / 120.0)
            / cos;
    (lat.to_degrees(), lon.to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference values from PROJ (cs2cs EPSG:25833 → EPSG:4326 and EPSG:25832 → EPSG:4326).
    #[test]
    fn matches_proj() {
        for (zone, e, n, lat, lon) in REFERENCE {
            let (la, lo) = to_wgs84(*zone, *e, *n);
            assert!((la - lat).abs() < 1e-7 && (lo - lon).abs() < 1e-7, "{e} {n}: {la} {lo} vs {lat} {lon}");
        }
    }

    const REFERENCE: &[(u8, f64, f64, f64, f64)] = &[
        (33, 392931.938, 5820647.869, 52.5254014376, 13.4217961426),
        (33, 300000.0, 5900000.0, 53.2116187546, 12.0047859900),
        (33, 450000.0, 5700000.0, 51.4489744069, 14.2804701292),
        (32, 690000.0, 5800000.0, 52.3173948924, 11.7876736871),
    ];
}
