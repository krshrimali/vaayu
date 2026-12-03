//! breeze: turn raw anemometer readings into a daily wind report.

mod beaufort;
mod reading;
mod report;

use std::{env, fs, process};

use reading::Reading;
use report::Report;

fn main() {
    let path = env::args().nth(1).unwrap_or_else(|| "data/readings.csv".into());
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("breeze: cannot read {path}: {err}");
            process::exit(1);
        }
    };

    let readings: Vec<Reading> = text
        .lines()
        .skip(1) // header
        .filter_map(|line| line.parse().ok())
        .collect();

    match Report::from_readings(&readings) {
        Some(report) => println!("{report}"),
        None => eprintln!("breeze: no valid readings in {path}"),
    }
}
