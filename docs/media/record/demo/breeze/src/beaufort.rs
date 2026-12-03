/// The Beaufort scale: upper bound in km/h for each force, and its name.
const SCALE: [(f64, &str); 12] = [
    (1.0, "Calm"),
    (5.0, "Light air"),
    (11.0, "Light breeze"),
    (19.0, "Gentle breeze"),
    (28.0, "Moderate breeze"),
    (38.0, "Fresh breeze"),
    (49.0, "Strong breeze"),
    (61.0, "Near gale"),
    (74.0, "Gale"),
    (88.0, "Strong gale"),
    (102.0, "Storm"),
    (117.0, "Violent storm"),
];

/// Names the wind for a speed, e.g. 24 km/h is a "Moderate breeze".
pub fn describe(speed_kmh: f64) -> (u8, &'static str) {
    for (force, (limit, name)) in SCALE.iter().enumerate() {
        if speed_kmh < *limit {
            return (force as u8, name);
        }
    }
    (12, "Hurricane")
}

/// Sixteen compass points, so 270° reads as "W" and 292° as "WNW".
pub fn compass(direction_deg: u16) -> &'static str {
    const POINTS: [&str; 16] = [
        "N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE",
        "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW",
    ];
    let index = ((direction_deg as f64 + 11.25) / 22.5) as usize % 16;
    POINTS[index]
}
