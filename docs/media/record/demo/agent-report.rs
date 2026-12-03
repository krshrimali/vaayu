use std::fmt;

use crate::beaufort;
use crate::reading::Reading;

/// A day of readings boiled down to the numbers a sailor cares about.
#[derive(Debug)]
pub struct Report {
    pub samples: usize,
    pub mean_kmh: f64,
    pub gust_kmh: f64,
    pub prevailing_deg: u16,
}

impl Report {
    pub fn from_readings(readings: &[Reading]) -> Option<Report> {
        if readings.is_empty() {
            return None;
        }
        let total: f64 = readings.iter().map(|r| r.speed_kmh).sum();
        let gust = strongest_window(readings, GUST_WINDOW_MIN);

        Some(Report {
            samples: readings.len(),
            mean_kmh: total / readings.len() as f64,
            gust_kmh: gust,
            prevailing_deg: prevailing_direction(readings),
        })
    }
}

/// Minutes of readings averaged into one gust figure.
const GUST_WINDOW_MIN: u32 = 10;

/// The highest mean speed over any `window` minutes, so a single noisy
/// sample cannot pass for a gust.
fn strongest_window(readings: &[Reading], window: u32) -> f64 {
    readings
        .iter()
        .map(|start| {
            let inside: Vec<f64> = readings
                .iter()
                .filter(|r| r.minute >= start.minute && r.minute < start.minute + window)
                .map(|r| r.speed_kmh)
                .collect();
            inside.iter().sum::<f64>() / inside.len() as f64
        })
        .fold(f64::MIN, f64::max)
}

/// The direction the wind blew from most often, in 22.5° buckets.
fn prevailing_direction(readings: &[Reading]) -> u16 {
    let mut buckets = [0usize; 16];
    for reading in readings {
        let index = ((reading.direction_deg as f64 + 11.25) / 22.5) as usize % 16;
        buckets[index] += 1;
    }
    let (best, _) = buckets
        .iter()
        .enumerate()
        .max_by_key(|(_, count)| **count)
        .unwrap();
    (best as f64 * 22.5) as u16
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (force, name) = beaufort::describe(self.mean_kmh);
        writeln!(f, "{} readings", self.samples)?;
        writeln!(f, "mean  {:5.1} km/h  force {force} · {name}", self.mean_kmh)?;
        writeln!(f, "gust  {:5.1} km/h", self.gust_kmh)?;
        write!(f, "from  {}", beaufort::compass(self.prevailing_deg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: u32, speed_kmh: f64) -> Reading {
        Reading { minute, speed_kmh, direction_deg: 270 }
    }

    #[test]
    fn a_lone_spike_is_not_a_gust() {
        let readings = [at(0, 10.0), at(5, 90.0), at(10, 10.0), at(15, 10.0)];
        assert_eq!(strongest_window(&readings, 10), 50.0);
    }
}
