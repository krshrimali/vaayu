use std::str::FromStr;

/// One sample from the anemometer: when, how fast, and from where.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub minute: u32,
    pub speed_kmh: f64,
    pub direction_deg: u16,
}

#[derive(Debug, PartialEq)]
pub enum ParseError {
    MissingField(&'static str),
    BadNumber(String),
    DirectionOutOfRange(u16),
}

impl FromStr for Reading {
    type Err = ParseError;

    /// Parses one CSV row: `minute,speed_kmh,direction_deg`.
    fn from_str(line: &str) -> Result<Self, Self::Err> {
        let mut fields = line.split(',').map(str::trim);
        let minute = number(fields.next(), "minute")?;
        let speed_kmh = number(fields.next(), "speed_kmh")?;
        let direction_deg = number(fields.next(), "direction_deg")?;
        if direction_deg >= 360 {
            return Err(ParseError::DirectionOutOfRange(direction_deg));
        }
        Ok(Reading { minute, speed_kmh, direction_deg })
    }
}

fn number<T: FromStr>(field: Option<&str>, name: &'static str) -> Result<T, ParseError> {
    let field = field.ok_or(ParseError::MissingField(name))?;
    field.parse().map_err(|_| ParseError::BadNumber(field.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_row() {
        let reading: Reading = "15, 22.5, 270".parse().unwrap();
        assert_eq!(reading.speed_kmh, 22.5);
        assert_eq!(reading.direction_deg, 270);
    }

    #[test]
    fn rejects_a_bad_direction() {
        let err = "15,22.5,400".parse::<Reading>().unwrap_err();
        assert_eq!(err, ParseError::DirectionOutOfRange(400));
    }
}
