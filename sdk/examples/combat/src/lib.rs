//! An example script: the armor penetration formula of UGAS 15.4 and the task of UGAS 10.4.

#![no_std]

use kepler_sdk::{Capture, ExecCalc, Execution, Run, Task, Wake, math, on_execution, state};

struct ArmorPenetration;

impl ExecCalc for ArmorPenetration {
    const SOURCE: &'static [Capture] = &[
        on_execution("AttackPower"),
        on_execution("ArmorPenetrationFlat"),
        on_execution("ArmorPenetrationPercent"),
        on_execution("CriticalChance"),
        on_execution("CriticalDamage"),
    ];
    const TARGET: &'static [Capture] = &[on_execution("Armor"), on_execution("DamageReduction")];

    fn execute(calc: &mut Execution) {
        let left = calc.target("Armor") - calc.source("ArmorPenetrationFlat");
        let armor = math::max(0.0, left) * (1.0 - calc.source("ArmorPenetrationPercent"));
        let mut damage = calc.source("AttackPower") * (1.0 - armor / (armor + 100.0));
        if calc.random() < calc.source("CriticalChance") {
            damage *= calc.source("CriticalDamage");
            calc.set_tag("Hit.Critical");
        }
        damage *= 1.0 - calc.target("DamageReduction");
        calc.add("Health", -damage);
    }
}

state! {
    struct WaitForHealthThreshold {
        threshold: f64,
        above: bool,
    }
}

impl WaitForHealthThreshold {
    fn check(&self, run: &mut Run) {
        let health = run.attribute("Health");
        let reached = if self.above {
            health > self.threshold
        } else {
            health < self.threshold
        };
        if reached {
            run.complete();
        }
    }
}

impl Task for WaitForHealthThreshold {
    const WAKES: &'static [Wake] = &[Wake::Attribute("Health")];

    fn start(run: &mut Run) -> Self {
        let task = Self {
            threshold: run.number("threshold"),
            above: match run.text("comparison").as_str() {
                "Greater" => true,
                "LessThan" => false,
                other => panic!("unknown comparison `{other}`"),
            },
        };
        task.check(run);
        task
    }

    fn wake(&mut self, _: Wake, run: &mut Run) {
        self.check(run);
    }
}

kepler_sdk::script! {
    calculation "ExecCalc_ArmorPenetration" = ArmorPenetration;
    task "WaitForHealthThreshold" = WaitForHealthThreshold;
}
