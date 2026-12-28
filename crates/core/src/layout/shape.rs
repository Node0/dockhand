//! Survival arithmetic. Always two numbers: failures survived for certain, and
//! failures survived in the best case. Calling RAID 50 "up to 2" alone misleads.
use super::{Raid10Kind, Raid10Layout};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Survival {
    /// Every combination of this many failed disks is survived.
    pub guaranteed: u32,
    /// Some combination of this many failed disks is survived.
    pub best_case: u32,
}

/// The redundancy structure of a layout, with disks as leaves in slot order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Leaf,
    /// Lost when any child is lost.
    Stripe(Vec<Shape>),
    /// Lost when every child is lost.
    Mirror(Vec<Shape>),
    /// Lost when more than `parity` children are lost.
    Parity {
        parity: u32,
        children: Vec<Shape>,
    },
    /// Native RAID 10. Lost when all `copies` disks of one cyclic window fail.
    /// Windows start every `step` disks: `copies` apart for an even near layout,
    /// one apart for far and offset layouts and for odd member counts.
    Windows {
        disks: u32,
        copies: u32,
        step: u32,
    },
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl Shape {
    pub fn raid10(disks: u32, layout: Raid10Layout) -> Shape {
        let copies = u32::from(layout.copies).max(1);
        let step = match layout.kind {
            Raid10Kind::Near => gcd(copies, disks.max(1)),
            Raid10Kind::Far | Raid10Kind::Offset => 1,
        };
        Shape::Windows { disks, copies, step }
    }

    pub fn leaves(&self) -> u32 {
        match self {
            Shape::Leaf => 1,
            Shape::Stripe(c) | Shape::Mirror(c) | Shape::Parity { children: c, .. } => {
                c.iter().map(Shape::leaves).sum()
            }
            Shape::Windows { disks, .. } => *disks,
        }
    }

    /// Whether the data survives with `failed[i]` marking leaf `i` as failed.
    pub fn survives(&self, failed: &[bool]) -> bool {
        debug_assert_eq!(failed.len() as u32, self.leaves());
        match self {
            Shape::Leaf => !failed[0],
            Shape::Stripe(children) => Self::lost_children(children, failed) == 0,
            Shape::Mirror(children) => Self::lost_children(children, failed) < children.len() as u32,
            Shape::Parity { parity, children } => Self::lost_children(children, failed) <= *parity,
            Shape::Windows { disks, copies, step } => {
                let n = *disks as usize;
                !(0..n)
                    .step_by((*step).max(1) as usize)
                    .any(|start| (0..*copies as usize).all(|offset| failed[(start + offset) % n]))
            }
        }
    }

    fn lost_children(children: &[Shape], failed: &[bool]) -> u32 {
        let mut at = 0;
        let mut lost = 0;
        for child in children {
            let width = child.leaves() as usize;
            if !child.survives(&failed[at..at + width]) {
                lost += 1;
            }
            at += width;
        }
        lost
    }

    /// The numbers the planner claims, computed from the structure. T-3 checks
    /// them against `enumerate`.
    pub fn claimed(&self) -> Survival {
        match self {
            Shape::Leaf => Survival { guaranteed: 0, best_case: 0 },
            Shape::Stripe(children) => {
                let each: Vec<Survival> = children.iter().map(Shape::claimed).collect();
                Survival {
                    guaranteed: each.iter().map(|s| s.guaranteed).min().unwrap_or(0),
                    best_case: each.iter().map(|s| s.best_case).sum(),
                }
            }
            Shape::Mirror(children) => Self::claimed_tolerating(children, children.len() as u32 - 1),
            Shape::Parity { parity, children } => {
                Self::claimed_tolerating(children, (*parity).min(children.len() as u32))
            }
            Shape::Windows { disks, copies, step } => {
                let best_case = if *step == 1 {
                    // One survivor in every cyclic window of `copies` disks.
                    disks - disks.div_ceil(*copies)
                } else if step == copies {
                    disks - disks / copies
                } else {
                    self.enumerate().best_case
                };
                Survival { guaranteed: copies.saturating_sub(1).min(*disks), best_case }
            }
        }
    }

    /// A node that survives while at most `tolerated` children are lost.
    fn claimed_tolerating(children: &[Shape], tolerated: u32) -> Survival {
        let each: Vec<(u32, Survival)> = children.iter().map(|c| (c.leaves(), c.claimed())).collect();
        // Cheapest way to lose tolerated + 1 children, minus one failure.
        let mut cost_to_lose: Vec<u32> = each.iter().map(|(_, s)| s.guaranteed + 1).collect();
        cost_to_lose.sort_unstable();
        let take = (tolerated as usize + 1).min(cost_to_lose.len());
        let guaranteed = cost_to_lose[..take].iter().sum::<u32>().saturating_sub(1);
        // Best case: lose `tolerated` children entirely, the ones where that
        // gains the most, and push the rest to their own best case.
        let mut gain: Vec<u32> = each.iter().map(|(leaves, s)| leaves - s.best_case).collect();
        gain.sort_unstable_by(|a, b| b.cmp(a));
        let base: u32 = each.iter().map(|(_, s)| s.best_case).sum();
        let best_case = base + gain.iter().take(tolerated as usize).sum::<u32>();
        Survival { guaranteed, best_case }
    }

    /// Every combination of failed disks, tried one by one. For up to about 24
    /// leaves. This is the reference the claimed numbers are tested against.
    pub fn enumerate(&self) -> Survival {
        let n = self.leaves();
        assert!(n <= 24, "exhaustive enumeration is for small layouts");
        // survived_all[k]: no failing combination of size k was found.
        let mut every = vec![true; n as usize + 1];
        let mut some = vec![false; n as usize + 1];
        let mut failed = vec![false; n as usize];
        for mask in 0u32..(1u32 << n) {
            for (i, slot) in failed.iter_mut().enumerate() {
                *slot = mask & (1 << i) != 0;
            }
            let k = mask.count_ones() as usize;
            if self.survives(&failed) {
                some[k] = true;
            } else {
                every[k] = false;
            }
        }
        let guaranteed = (0..=n as usize).take_while(|&k| every[k]).count() as u32 - 1;
        let best_case = (0..=n as usize).rev().find(|&k| some[k]).unwrap_or(0) as u32;
        Survival { guaranteed, best_case }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaves(n: usize) -> Vec<Shape> {
        vec![Shape::Leaf; n]
    }

    #[test]
    fn raid50_survives_one_for_certain_and_two_in_different_legs() {
        let leg = || Shape::Parity { parity: 1, children: leaves(4) };
        let fifty = Shape::Stripe(vec![leg(), leg()]);
        assert_eq!(fifty.claimed(), Survival { guaranteed: 1, best_case: 2 });
        assert_eq!(fifty.enumerate(), fifty.claimed());
        // Two failures in the same leg lose the array.
        assert!(!fifty.survives(&[true, true, false, false, false, false, false, false]));
        assert!(fifty.survives(&[true, false, false, false, true, false, false, false]));
    }

    #[test]
    fn odd_native_raid10_uses_cyclic_windows() {
        let layout = Raid10Layout { kind: Raid10Kind::Near, copies: 2 };
        let five = Shape::raid10(5, layout);
        assert_eq!(five.claimed(), five.enumerate());
        assert_eq!(five.claimed(), Survival { guaranteed: 1, best_case: 2 });
    }
}
