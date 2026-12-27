//! Puts wires that share a gap between blocks next to each other.
//!
//! This is what ELK and others call orthogonal edge routing: each straight run gets a track of its
//! own, in an order that makes few wires cross, and tracks are as far apart as there is room for.

use std::collections::BTreeMap;

use crate::routing::{Area, FINE};

/// The distance between two tracks if there is room for it.
const SPACING: i32 = 8 * FINE;
/// Gaps up to this size are used evenly. In larger ones, wires stay near the blocks.
const NARROW: i32 = 96 * FINE;
/// Runs that are this far apart to begin with never change sides.
const APART: i32 = 40 * FINE;
/// How often to look for room that is left once the most crowded tracks are settled.
const ROUNDS: usize = 16;

/// A straight part of a bundle, from one turn to another. Lengths are in units of 1 / [`FINE`].
#[derive(Clone, Debug, Default)]
pub(crate) struct Run {
    pub is_vertical: bool,
    /// Its position across: the height of a horizontal run.
    pub at: i32,
    /// Where it touches blocks, along its direction. Such a run cannot move.
    pub ports: Vec<i32>,
    /// The runs that begin, end or pass at this one, and whether they are on the side where
    /// positions are larger.
    pub turns: Vec<(usize, bool)>,
}

/// What limits a run.
#[derive(Clone, Copy, Debug)]
struct Limits {
    /// The part of its direction that it takes up.
    from: i32,
    to: i32,
    /// The free space around it.
    low: i32,
    high: i32,
    is_fixed: bool,
}

/// Gives all runs of one direction their final positions.
pub(crate) fn spread(runs: &mut [Run], is_vertical: bool, obstacles: &[Area], bounds: Area) {
    let ids: Vec<usize> =
        (0..runs.len()).filter(|&run| runs[run].is_vertical == is_vertical).collect();
    let limits: Vec<Limits> = ids.iter().map(|&run| limits(runs, run, obstacles, bounds)).collect();
    // Those that are fixed at the same position count as one, or others could end up between them.
    let mut fixed = BTreeMap::new();
    let same: Vec<usize> = (0..ids.len())
        .map(|run| match limits[run].is_fixed {
            true => *fixed.entry(limits[run].low).or_insert(run),
            false => run,
        })
        .collect();
    let mut weights: BTreeMap<(usize, usize), i32> = BTreeMap::new();
    for a in 0..ids.len() {
        for b in 0..a {
            if let Some(weight) = preference(runs, (ids[a], &limits[a]), (ids[b], &limits[b])) {
                let (a, b, weight) = if same[a] > same[b] {
                    (same[a], same[b], weight)
                } else {
                    (same[b], same[a], -weight)
                };
                *weights.entry((a, b)).or_default() += weight;
            }
        }
    }
    let pairs: Vec<_> = weights
        .into_iter()
        .map(|((a, b), weight)| if weight > 0 { (a, b, weight) } else { (b, a, -weight) })
        .collect();
    for group in connected(ids.len(), &pairs) {
        let index = |run: usize| group.binary_search(&run).ok();
        let pairs: Vec<_> = pairs
            .iter()
            .filter_map(|&(a, b, weight)| Some((index(a)?, index(b)?, weight)))
            .collect();
        let limits: Vec<Limits> = group.iter().map(|&run| limits[run]).collect();
        let wishes: Vec<i32> = group.iter().map(|&run| runs[ids[run]].at).collect();
        let places = Channel::new(&limits, &wishes, &pairs).places();
        for (&run, place) in group.iter().zip(places) {
            runs[ids[run]].at = place;
        }
    }
}

fn limits(runs: &[Run], run: usize, obstacles: &[Area], bounds: Area) -> Limits {
    let Run { is_vertical, at, ports, turns } = &runs[run];
    let ends = || ports.iter().copied().chain(turns.iter().map(|&(turn, _)| runs[turn].at));
    let (from, to) = (ends().min().unwrap_or(0), ends().max().unwrap_or(0));
    if !ports.is_empty() {
        return Limits { from, to, low: *at, high: *at, is_fixed: true };
    }
    let (mut low, mut high) =
        if *is_vertical { (bounds.left, bounds.right) } else { (bounds.top, bounds.bottom) };
    for area in obstacles {
        let Area { left, top, right, bottom } = *area;
        let (along, across) = if *is_vertical {
            ((top, bottom), (left, right))
        } else {
            ((left, right), (top, bottom))
        };
        if along.0 < to && from < along.1 {
            if across.1 <= *at {
                low = low.max(across.1);
            } else if across.0 >= *at {
                high = high.min(across.0);
            }
        }
    }
    Limits { from, to, low, high, is_fixed: false }
}

/// Which of two runs should come first. Positive if it is the first one, and larger the more that
/// matters. `None` if they are not in each other's way.
fn preference(runs: &[Run], a: (usize, &Limits), b: (usize, &Limits)) -> Option<i32> {
    let ((a, of_a), (b, of_b)) = (a, b);
    let apart = of_a.to < of_b.from || of_b.to < of_a.from;
    let never_meet = of_a.high <= of_b.low || of_b.high <= of_a.low;
    if apart || never_meet || of_a.is_fixed && of_b.is_fixed {
        return None;
    }
    // Those that begin on different lines stay in that order, unless they are in the same gap. That
    // way there is always a solution: everyone stays on their line.
    let far = runs[b].at - runs[a].at;
    let same_gap = (of_a.low, of_a.high) == (of_b.low, of_b.high);
    if far != 0 && !same_gap || far.abs() > APART {
        return Some(far.signum() * FORCED);
    }
    // Next to a fixed run, there may be room on one side only.
    for (fixed, other, sign) in [(of_a, of_b, 1), (of_b, of_a, -1)] {
        if fixed.is_fixed {
            let (before, after) = (fixed.low - other.low, other.high - fixed.high);
            if before.min(after) < SPACING {
                return Some(if after > before { sign * FORCED } else { -sign * FORCED });
            }
        }
    }
    let cost = |first: usize, second: usize| {
        let (of_first, of_second) = if first == a { (of_a, of_b) } else { (of_b, of_a) };
        let mut cost = 0;
        for &(turn, is_after) in &runs[first].turns {
            let at = runs[turn].at;
            // On its way out, this one crosses the second run.
            cost += i32::from(is_after && of_second.from < at && at < of_second.to);
            // Or it even runs along with a part of the other bundle, and nobody can tell them apart.
            let joins = |&(other, is_after): &(usize, bool)| !is_after && runs[other].at == at;
            cost += CONFUSION * i32::from(is_after && runs[second].turns.iter().any(joins));
        }
        for &(turn, is_after) in &runs[second].turns {
            let at = runs[turn].at;
            cost += i32::from(!is_after && of_first.from < at && at < of_first.to);
        }
        cost
    };
    let better = 4 * (cost(b, a) - cost(a, b));
    // If nothing else matters, they stay the way they are.
    Some(better + if far >= 0 { 1 } else { -1 })
}

/// Together with others, a weight can be a bit less than this.
const FORCED: i32 = 10_000;
const CONFUSION: i32 = 100;

/// Runs that limit each other, directly or through others.
fn connected(count: usize, pairs: &[(usize, usize, i32)]) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..count).collect();
    fn first(group: &mut [usize], mut run: usize) -> usize {
        while group[run] != run {
            group[run] = group[group[run]];
            run = group[run];
        }
        run
    }
    for &(a, b, _) in pairs {
        let (a, b) = (first(&mut group, a), first(&mut group, b));
        group[a.max(b)] = a.min(b);
    }
    let mut groups = vec![Vec::new(); count];
    for run in 0..count {
        groups[first(&mut group, run)].push(run);
    }
    groups.retain(|group| !group.is_empty());
    groups
}

/// Runs that share the gaps they are in.
struct Channel<'a> {
    limits: &'a [Limits],
    wishes: &'a [i32],
    /// From left to right, or from top to bottom.
    order: Vec<usize>,
    /// For each run, those that have to be before and after it.
    before: Vec<Vec<usize>>,
    after: Vec<Vec<usize>>,
}

impl Channel<'_> {
    fn new<'a>(
        limits: &'a [Limits],
        wishes: &'a [i32],
        pairs: &[(usize, usize, i32)],
    ) -> Channel<'a> {
        let order = order(limits.len(), pairs);
        let mut rank = vec![0; order.len()];
        order.iter().enumerate().for_each(|(at, &run)| rank[run] = at);
        let (mut before, mut after) =
            (vec![Vec::new(); order.len()], vec![Vec::new(); order.len()]);
        for &(a, b, _) in pairs {
            let (first, second) = if rank[a] < rank[b] { (a, b) } else { (b, a) };
            after[first].push(second);
            before[second].push(first);
        }
        Channel { limits, wishes, order, before, after }
    }

    fn places(&self) -> Vec<i32> {
        let mut settled: Vec<Option<i32>> =
            self.limits.iter().map(|limits| limits.is_fixed.then_some(limits.low)).collect();
        let mut distance = SPACING;
        for _ in 0..ROUNDS {
            distance = self.widest(&settled);
            if distance == SPACING {
                break;
            }
            // The most crowded ones are as far apart as they can be. Others may still have room.
            let (low, high) = self.ranges(&settled, distance);
            let open = || (0..low.len()).filter(|&run| settled[run].is_none());
            let Some(least) = open().map(|run| high[run] - low[run]).min() else { break };
            let crowded: Vec<usize> = open().filter(|&run| high[run] - low[run] == least).collect();
            for run in crowded {
                settled[run] = Some(self.inside(run, low[run]));
            }
        }

        let (low, high) = self.ranges(&settled, distance);
        let steps = |neighbours: &[Vec<usize>], order: &mut dyn Iterator<Item = &usize>| {
            let mut steps = vec![0; low.len()];
            for &run in order {
                steps[run] =
                    neighbours[run].iter().map(|&other| steps[other] + 1).max().unwrap_or(0);
            }
            steps
        };
        let from_start = steps(&self.before, &mut self.order.iter());
        let from_end = steps(&self.after, &mut self.order.iter().rev());
        let mut places = vec![0; low.len()];
        for &run in &self.order {
            let limits = &self.limits[run];
            let middle = if limits.high - limits.low <= NARROW {
                (limits.low + limits.high) / 2
            } else {
                self.wishes[run]
            };
            let wish = middle + (from_start[run] - from_end[run]) * distance / 2;
            let pushed = self.before[run].iter().map(|&other| places[other] + distance).max();
            let place = wish.min(high[run]).max(low[run]).max(pushed.unwrap_or(i32::MIN));
            places[run] = settled[run].unwrap_or_else(|| self.inside(run, place));
        }
        places
    }

    /// Whatever else happens, no wire may run through a block.
    fn inside(&self, run: usize, place: i32) -> i32 {
        let Limits { low, high, .. } = self.limits[run];
        place.clamp(low, high)
    }

    /// The largest distance that is possible between any two neighbours.
    fn widest(&self, settled: &[Option<i32>]) -> i32 {
        let is_possible = |distance: i32| {
            let (low, high) = self.ranges(settled, distance);
            (0..low.len()).all(|run| settled[run].is_some() || low[run] <= high[run])
        };
        if is_possible(SPACING) {
            return SPACING;
        }
        let (mut possible, mut impossible) = (0, SPACING);
        while impossible - possible > 1 {
            let middle = (possible + impossible) / 2;
            if is_possible(middle) { possible = middle } else { impossible = middle }
        }
        possible
    }

    /// How far each run could go in both directions if all of them keep a distance.
    fn ranges(&self, settled: &[Option<i32>], distance: i32) -> (Vec<i32>, Vec<i32>) {
        let mut low: Vec<i32> = self.limits.iter().map(|limits| limits.low + distance).collect();
        let mut high: Vec<i32> = self.limits.iter().map(|limits| limits.high - distance).collect();
        for &run in &self.order {
            let pushed = self.before[run].iter().map(|&other| low[other] + distance).max();
            low[run] = settled[run].unwrap_or(low[run].max(pushed.unwrap_or(i32::MIN)));
        }
        for &run in self.order.iter().rev() {
            let pushed = self.after[run].iter().map(|&other| high[other] - distance).min();
            high[run] = settled[run].unwrap_or(high[run].min(pushed.unwrap_or(i32::MAX)));
        }
        (low, high)
    }
}

/// An order that agrees with the preferences as far as they agree with each other. This is the
/// method of Eades, Lin and Smyth, with weights. Those that are [`FORCED`] go before all others.
fn order(count: usize, pairs: &[(usize, usize, i32)]) -> Vec<usize> {
    let mut first = vec![Vec::new(); count];
    let mut second = vec![Vec::new(); count];
    // Forced ones and others, for each run that is still there.
    let (mut out, mut into) = (vec![[0; 2]; count], vec![[0; 2]; count]);
    let parts = |weight: i32| if weight > FORCED / 2 { [1, 0] } else { [0, weight] };
    let change = |sum: &mut [i32; 2], weight: i32, sign: i32| {
        for (sum, part) in sum.iter_mut().zip(parts(weight)) {
            *sum += sign * part;
        }
    };
    for &(a, b, weight) in pairs {
        first[a].push((b, weight));
        second[b].push((a, weight));
        change(&mut out[a], weight, 1);
        change(&mut into[b], weight, 1);
    }
    let mut left: Vec<usize> = (0..count).collect();
    let (mut start, mut end) = (Vec::new(), Vec::new());
    while !left.is_empty() {
        let last = left.iter().position(|&run| out[run] == [0, 0] && into[run] != [0, 0]);
        let best = (0..left.len()).min_by_key(|&at| {
            let ([forced, into], [_, out]) = (into[left[at]], out[left[at]]);
            (forced, into > 0, into - out, at)
        });
        let run = left.remove(last.or(best).unwrap_or(0));
        for &(other, weight) in &first[run] {
            change(&mut into[other], weight, -1);
        }
        for &(other, weight) in &second[run] {
            change(&mut out[other], weight, -1);
        }
        if last.is_some() { end.push(run) } else { start.push(run) }
    }
    end.reverse();
    start.extend(end);
    start
}
