# January 1 of `first` up to, but not including, January 1 of `end`.
fn leap_years_through(year: Int) -> Int {
    year / 4 - year / 100 + year / 400
}

fn days(first: Int, end: Int) -> Int {
    if end > first {
        let extra = leap_years_through(end - 1) - leap_years_through(first - 1);
        (end - first) * 365 + extra
    } else { 0 }
}

fn main() -> Int { days(2000, 2400) }
