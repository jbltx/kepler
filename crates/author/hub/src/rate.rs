//! How much one caller may do in a time.

use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv6Addr},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

/// A caller may spend `burst` at once, and gets `each_second` back.
#[derive(Clone, Copy, Debug)]
pub struct Rate {
    pub each_second: f64,
    pub burst: f64,
}

/// Callers that are remembered before the first look for those that owe nothing any more.
const MANY: usize = 1024;

/// What each caller owes.
pub(crate) struct Debts<K> {
    rate: Rate,
    debts: Mutex<BTreeMap<K, (f64, Instant)>>,
}

impl<K: Ord + Clone> Debts<K> {
    pub fn new(rate: Rate) -> Self {
        Self {
            rate,
            debts: Mutex::default(),
        }
    }

    /// Whether the caller can pay for one more. If not, it costs nothing.
    pub fn try_pay(&self, caller: &K, now: Instant) -> bool {
        self.change(caller, now, |debt| {
            let can_pay = debt + 1.0 <= self.rate.burst;
            (if can_pay { debt + 1.0 } else { debt }, can_pay)
        })
    }

    /// Lets the caller pay, and gives how long it must wait now. That is never longer than `most`.
    pub fn pay(&self, caller: &K, cost: f64, most: Duration, now: Instant) -> Duration {
        let Rate { each_second, burst } = self.rate;
        self.change(caller, now, |debt| {
            let debt = (debt + cost).min(burst + most.as_secs_f64() * each_second);
            let wait = Duration::try_from_secs_f64((debt - burst) / each_second);
            // An error if it is negative.
            (debt, wait.unwrap_or_default().min(most))
        })
    }

    fn change<T>(&self, caller: &K, now: Instant, change: impl FnOnce(f64) -> (f64, T)) -> T {
        let mut debts = self.debts.lock().unwrap_or_else(PoisonError::into_inner);
        let left = |(debt, since): &(f64, Instant)| {
            debt - now.saturating_duration_since(*since).as_secs_f64() * self.rate.each_second
        };
        if debts.len() >= MANY {
            debts.retain(|_, debt| left(debt) > 0.0);
        }
        let debt = debts.get(caller).map_or(0.0, |debt| left(debt).max(0.0));
        let (debt, result) = change(debt);
        debts.insert(caller.clone(), (debt, now));
        result
    }
}

/// One caller for all addresses that one machine can easily have.
pub(crate) fn caller(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => {
            let [a, b, c, d, ..] = address.segments();
            Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0).into()
        }
        address => address,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: Rate = Rate {
        each_second: 2.0,
        burst: 4.0,
    };
    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn a_caller_can_spend_its_burst_and_then_waits() {
        let debts = Debts::new(RATE);
        let start = Instant::now();
        let pay = |who, cost, now| debts.pay(&who, cost, MINUTE, now);
        assert_eq!(pay("ada", 4.0, start), Duration::ZERO);
        assert_eq!(pay("ada", 3.0, start), Duration::from_millis(1500));
        assert_eq!(pay("bob", 1.0, start), Duration::ZERO);
        // It owed 7 and got 6 back.
        let later = start + Duration::from_secs(3);
        assert_eq!(pay("ada", 3.0, later), Duration::ZERO);
        assert_eq!(pay("ada", 1e9, later), MINUTE);
        assert_eq!(pay("ada", 0.0, later + MINUTE), Duration::ZERO);
    }

    #[test]
    fn what_a_caller_can_not_pay_costs_nothing() {
        let debts = Debts::new(RATE);
        let start = Instant::now();
        let paid = (0..10).filter(|_| debts.try_pay(&"ada", start)).count();
        assert_eq!(paid, 4);
        let later = start + Duration::from_millis(500);
        assert!(debts.try_pay(&"ada", later));
        assert!(!debts.try_pay(&"ada", later));
    }

    #[test]
    fn old_callers_are_forgotten() {
        let debts = Debts::new(RATE);
        let start = Instant::now();
        for i in 0..MANY {
            debts.try_pay(&i, start);
        }
        debts.try_pay(&MANY, start + MINUTE);
        assert_eq!(debts.debts.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_machine_is_one_caller() {
        let of = |address: &str| caller(address.parse().unwrap());
        assert_eq!(of("2001:db8:1:2::1"), of("2001:db8:1:2:ffff::9"));
        assert_ne!(of("2001:db8:1:2::1"), of("2001:db8:1:3::1"));
        assert_eq!(of("::ffff:10.0.0.1"), of("10.0.0.1"));
        assert_ne!(of("10.0.0.1"), of("10.0.0.2"));
    }
}
