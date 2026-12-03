# breeze

Turn a day of raw anemometer readings into a wind report a sailor can read
at a glance.

## How a reading becomes a report

```mermaid
flowchart TD
    csv[(readings.csv)] --> parse[Reading::from_str]
    parse -->|valid rows| report[Report::from_readings]
    parse -.->|bad rows| skip([skipped])
    report --> scale[beaufort::describe]
    report --> compass[beaufort::compass]
    scale --> out[/daily report/]
    compass --> out
```

## The Beaufort scale

| Force | Name          | km/h    | At sea         |
| ----: | ------------- | ------: | -------------- |
| 0     | Calm          | < 1     | Mirror-flat    |
| 3     | Gentle breeze | 11 – 19 | Crests break   |
| 5     | Fresh breeze  | 28 – 38 | White horses   |
| 8     | Gale          | 61 – 74 | Spray blows    |

## Usage

```sh
cargo run -- data/readings.csv
```

Output:

```text
144 readings
mean   18.6 km/h  force 3 · Gentle breeze
gust   32.9 km/h
from  W
```

- [x] Parse readings, skipping bad rows
- [x] Mean, gust and prevailing direction
- [ ] A rolling **gust window** instead of the single peak
