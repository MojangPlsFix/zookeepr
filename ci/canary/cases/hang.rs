//! Hang-prone code under a strong test: mutants that loop forever (`n -= 1` -> `n /= 1`) must be
//! counted as caught (timeout), so the gate stays green.

pub fn count_down(mut n: u64) -> u64 {
    let mut steps = 0;
    while n > 0 {
        n -= 1;
        steps += 1;
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_every_step() {
        assert_eq!(count_down(0), 0);
        assert_eq!(count_down(1), 1);
        assert_eq!(count_down(5), 5);
    }
}
