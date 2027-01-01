//! What --overlaps and --floaters print: which parts are inside each other,
//! and which touch nothing at all. Both go by the shapes themselves and
//! not by their boxes. The parts are those that --boxes finds.
use super::bounds::placed;
use super::boxes::{find, table, Parts, TOUCH};
use super::measure::Measure;
use super::*;
use std::cmp::Ordering as Order;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicUsize};

type Point = [f32; 3];

/// Less than this is a touch: twice that of boxes, since both sides of a
/// joint are rounded.
const LEAST: f32 = 2.0 * TOUCH;
/// Things that are no farther apart than this touch each other, unless another
/// margin is given.
const TOUCHES: f32 = 2.0 * LEAST;
/// The most cells that are looked at for one pair, and for all of them
/// together, though every pair gets some.
const MOST_CELLS: usize = 200_000;
/// The same for all that touch nothing, to say how far they are from others.
const GAP_CELLS: usize = 100_000_000;
/// And for a quick look.
const FEW_CELLS: usize = 300;
const ALL_CELLS: usize = 2_000_000_000;
const SOME_CELLS: usize = 4_000;
/// The most pairs that are compared.
const MOST_PAIRS: usize = 50_000_000;
/// More rows than this are put together by the names of the functions.
const MOST_ROWS: usize = 60;

/// Something that can be inside another thing, or touch it.
struct Body {
    label: String,
    bound: Aabb,
    solid: Measure,
    /// Whether it is only there to be touched, and never floats itself.
    fixed: bool,
}

/// The parts to compare. With names, those. Without, each function that adds
/// a shape of its own, but none inside another: a function that only puts
/// others together is looked into. What the drawn function adds itself, such
/// as a floor, is one body that stays. With names, so is all the rest, and
/// only `rest` asks for it.
fn bodies(
    option: &str,
    source: &str,
    entry: &str,
    chosen: &[Parameter],
    folder: &Path,
    names: &str,
    rest: bool,
) -> Result<Vec<Body>> {
    let mut found = find(source, entry, chosen, folder, names, true)
        .map_err(|e| e.replace("--boxes", option))?;
    // Construction has only loaded the maps that a scatter needed.
    let memory = &mut found.memory;
    for path in &memory.maps[memory.heights.len()..] {
        let map = heights::shared(&memory.folder.join(&**path))?;
        memory.heights.push(map);
    }
    let (parts, memory) = (&found.parts, &found.memory);
    let all = found.wanted.all();
    let picked: Vec<bool> = (0..parts.parts.len())
        .map(|i| {
            if all {
                i > 0 && parts.parts[i].own
            } else {
                found.shown.contains(&i)
            }
        })
        .collect();
    let covered =
        |part: Option<usize>| part.is_some_and(|part| parts.line_of(part).any(|i| picked[i]));
    let mut bodies = Vec::new();
    let mut add = |label: &str, solids: Vec<Shape>, fixed: bool| -> Result<()> {
        // Cards are flat, and a volume such as smoke holds nothing.
        let mut hard = Vec::new();
        for solid in solids {
            if let Some(solid) = cards::solids(&solid)? {
                let [solid, _] = volumes::part(&solid, &memory.materials)?;
                hard.extend(solid);
            }
        }
        let solid = match hard.len() {
            0 => return Ok(()),
            1 => hard.remove(0),
            _ => {
                let radius = hard.iter().map(|s| s.radius).fold(0.0, f32::max);
                Node::new(3, radius, Kind::Fold(instruction(UNION, &[0.0]), hard))?
            }
        };
        bodies.push(Body {
            label: label.to_owned(),
            bound: placed(&solid, &Placement::WORLD, true, &mut 512),
            solid: Measure::new(&solid, &memory.heights)?,
            fixed,
        });
        Ok(())
    };
    for (i, part) in parts.parts.iter().enumerate() {
        if picked[i] && !part.shapes_others && !covered(part.parent) {
            add(&found.labels[i], Parts::placed(&part.solids)?, false)?;
        }
    }
    if all || rest {
        let loose = parts.loose.iter().filter(|(parent, _)| !covered(*parent));
        let loose: Vec<_> = loose.map(|(_, solid)| solid.clone()).collect();
        add(entry, Parts::placed(&loose)?, true)?;
    }
    Ok(bodies)
}

/// Does every job on all threads. The results come in the order of the jobs.
fn spread<T: Send>(jobs: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, T)> = std::thread::scope(|scope| {
        let run = || {
            let mut done = Vec::new();
            loop {
                let job = next.fetch_add(1, Ordering::Relaxed);
                if job >= jobs {
                    return done;
                }
                done.push((job, work(job)));
            }
        };
        let running: Vec<_> = (0..threads.min(jobs)).map(|_| scope.spawn(run)).collect();
        running
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect()
    });
    done.sort_by_key(|(job, _)| *job);
    done.into_iter().map(|(_, result)| result).collect()
}

/// A box where two parts may overlap, and how deep they could at most do so
/// anywhere in it: the lowest that the larger of their two distances can be.
struct Cell {
    lowest: f32,
    centre: Point,
    half: Point,
}
impl Ord for Cell {
    fn cmp(&self, other: &Self) -> Order {
        // The heap gives the greatest first, which is to be the lowest here.
        other.lowest.total_cmp(&self.lowest)
    }
}
impl PartialOrd for Cell {
    fn partial_cmp(&self, other: &Self) -> Option<Order> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Cell {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Cell {}

/// A distance changes by no more than the sample moves. So the one in the
/// middle of a cell tells how low it can be anywhere in there, and most cells
/// need no closer look. What is thin is not missed, as between the points of
/// a grid. Two that touch over a large area can need more than `most` cells.
/// Then only what was found by that time counts.
fn overlap(a: &Body, b: &Body, margin: f32, most: usize) -> Option<(f32, Point)> {
    let shared = Aabb {
        min: [0, 1, 2].map(|i| a.bound.min[i].max(b.bound.min[i])),
        max: [0, 1, 2].map(|i| a.bound.max[i].min(b.bound.max[i])),
    };
    if shared.half().iter().any(|half| 2.0 * half <= margin) {
        return None;
    }
    let mut best = (f32::MAX, shared.centre());
    let look = |centre: Point, half: Point, best: &mut (f32, Point)| {
        let d = a.solid.distance(centre).max(b.solid.distance(centre));
        if d < best.0 {
            *best = (d, centre);
        }
        let reach = half[0].hypot(half[1]).hypot(half[2]);
        Cell {
            lowest: d - reach,
            centre,
            half,
        }
    };
    // In the middle of an overlap, both surfaces are half its depth away.
    let limit = -0.5 * margin;
    let mut cells = BinaryHeap::from([look(shared.centre(), shared.half(), &mut best)]);
    for _ in 0..most {
        let Some(cell) = cells.pop() else { break };
        if cell.lowest > limit.min(1.05 * best.0) {
            cells.clear();
            break;
        }
        let long = (0..3).max_by(|i, j| cell.half[*i].total_cmp(&cell.half[*j]));
        let long = long.unwrap_or(0);
        let mut half = cell.half;
        half[long] *= 0.5;
        for side in [-1.0, 1.0] {
            let mut centre = cell.centre;
            centre[long] += side * half[long];
            let cell = look(centre, half, &mut best);
            if cell.lowest <= limit {
                cells.push(cell);
            }
        }
    }
    let (d, at) = best;
    (d < limit).then_some((-2.0 * d, at))
}

/// The pairs whose boxes share more than `by` along every axis, or are no
/// farther apart than that if it is below 0. Only
/// bodies that share some of x are looked at, since a scene can have more
/// pairs than fit in memory.
fn near(option: &str, bodies: &[Body], by: f32) -> Result<Vec<(u32, u32)>> {
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by(|a, b| bodies[*a].bound.min[0].total_cmp(&bodies[*b].bound.min[0]));
    let mut pairs = Vec::new();
    for (i, &a) in order.iter().enumerate() {
        let one = &bodies[a].bound;
        for &b in &order[i + 1..] {
            let other = &bodies[b].bound;
            if other.min[0] - one.max[0] > (-by).max(0.0) {
                break;
            }
            let shares =
                |k: &usize| one.max[*k].min(other.max[*k]) - one.min[*k].max(other.min[*k]);
            if [0, 1, 2].iter().all(|k| shares(k) > by) {
                pairs.push((a.min(b) as u32, a.max(b) as u32));
            }
        }
        if pairs.len() > MOST_PAIRS {
            return Err(format!(
                "{option}: {} parts are too many to compare. Name some of the functions",
                bodies.len()
            ));
        }
    }
    pairs.sort_unstable();
    Ok(pairs)
}

/// The rows under their titles. If there are many, only the first for each two
/// functions, which are named in the columns `by`, and how many there are.
fn listed(titles: &[&str], by: [usize; 2], rows: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let mut titles: Vec<String> = titles.iter().map(|title| title.to_string()).collect();
    if rows.len() <= MOST_ROWS {
        return [vec![titles], rows].concat();
    }
    let name = |label: &str| {
        let last = label.rsplit('/').next().unwrap_or(label);
        last.split('#').next().unwrap_or(last).to_owned()
    };
    let mut places: HashMap<[String; 2], usize> = HashMap::new();
    let mut kinds: Vec<(usize, Vec<String>)> = Vec::new();
    for row in rows {
        let mut key = by.map(|i| name(&row[i]));
        key.sort_unstable();
        let place = *places.entry(key).or_insert(kinds.len());
        if place == kinds.len() {
            kinds.push((0, row));
        }
        kinds[place].0 += 1;
    }
    titles.insert(0, "count".into());
    let kinds = kinds.into_iter().map(|(count, mut row)| {
        row.insert(0, count.to_string());
        row
    });
    [titles].into_iter().chain(kinds).collect()
}

/// The parts that are inside each other by more than `margin`, the deepest
/// first.
pub fn overlaps(
    source: &str,
    entry: &str,
    chosen: &[Parameter],
    folder: &Path,
    names: &str,
    margin: Option<f32>,
) -> Result<String> {
    let margin = margin.unwrap_or(LEAST);
    let bodies = bodies("--overlaps", source, entry, chosen, folder, names, false)?;
    if bodies.len() < 2 {
        return Err("--overlaps needs two parts or more to compare".into());
    }
    let pairs = near("--overlaps", &bodies, margin)?;
    let most = (ALL_CELLS / pairs.len().max(1)).clamp(SOME_CELLS, MOST_CELLS);
    let results = spread(pairs.len(), |i| {
        let (a, b) = pairs[i];
        overlap(&bodies[a as usize], &bodies[b as usize], margin, most)
    });
    let mut deep: Vec<_> = pairs
        .into_iter()
        .zip(results)
        .filter_map(|((a, b), result)| {
            let (depth, at) = result?;
            Some((depth, &bodies[a as usize], &bodies[b as usize], at))
        })
        .collect();
    if deep.is_empty() {
        return Ok("no overlaps found\n".into());
    }
    deep.sort_by(|a, b| b.0.total_cmp(&a.0));
    let rows = deep.into_iter().map(|(depth, a, b, at)| {
        let mut row = vec![a.label.clone(), b.label.clone(), dump::short(depth)];
        row.extend(at.map(dump::short));
        row
    });
    let rows = listed(
        &["part", "other", "deep", "x", "y", "z"],
        [0, 1],
        rows.collect(),
    );
    let mut out = String::new();
    table(&rows, &mut out);
    Ok(out)
}

/// How near `a` comes to something else, if that is less than `within`: the
/// least of `far`, the distance to it, anywhere in `a`. Below 0 it is inside.
/// No closer look is taken once it is known to be `enough`.
///
/// It goes by cells, as `overlap` does. One that is not near `a` is of no use,
/// and neither is one that is farther from the other thing than the nearest
/// place so far.
fn reach(
    a: &Body,
    area: Aabb,
    within: f32,
    enough: f32,
    far: impl Fn(Point) -> f32,
    most: usize,
) -> Option<f32> {
    let mut best = within;
    let look = |centre: Point, half: Point, best: &mut f32| {
        let (own, other) = (a.solid.distance(centre), far(centre));
        // From here to `a` is `own`, and the other is no farther from there.
        *best = best.min(other + own.max(0.0));
        let reach = half[0].hypot(half[1]).hypot(half[2]);
        (own <= reach).then_some(Cell {
            lowest: other - reach,
            centre,
            half,
        })
    };
    let mut cells = BinaryHeap::new();
    cells.extend(look(area.centre(), area.half(), &mut best));
    for _ in 0..most {
        let Some(cell) = cells.pop() else { break };
        if best <= enough || cell.lowest >= best - 0.004 * best.abs() {
            break;
        }
        let long = (0..3).max_by(|i, j| cell.half[*i].total_cmp(&cell.half[*j]));
        let long = long.unwrap_or(0);
        let mut half = cell.half;
        half[long] *= 0.5;
        for side in [-1.0, 1.0] {
            let mut centre = cell.centre;
            centre[long] += side * half[long];
            let cell = look(centre, half, &mut best);
            cells.extend(cell.filter(|cell| cell.lowest < best));
        }
    }
    (best < within).then_some(best)
}

/// Whether these are no farther apart than `margin`.
fn touches(a: &Body, b: &Body, margin: f32, most: usize) -> bool {
    let (one, other) = (a.bound.grow(margin), b.bound.grow(margin));
    let shared = Aabb {
        min: [0, 1, 2].map(|i| one.min[i].max(other.min[i])),
        max: [0, 1, 2].map(|i| one.max[i].min(other.max[i])),
    };
    // Just more than a touch, so that a touch is less.
    reach(
        a,
        shared,
        1.001 * margin,
        margin,
        |p| b.solid.distance(p),
        most,
    )
    .is_some()
}

/// The parts with nothing nearer than `margin`, and how far the nearest other
/// thing is. There is a floor at the lowest point of the model, which
/// counts as a thing.
pub fn floaters(
    source: &str,
    entry: &str,
    chosen: &[Parameter],
    folder: &Path,
    names: &str,
    margin: Option<f32>,
) -> Result<String> {
    let margin = margin.unwrap_or(TOUCHES);
    let bodies = bodies("--floaters", source, entry, chosen, folder, names, true)?;
    let mut beside: Vec<Vec<usize>> = vec![Vec::new(); bodies.len()];
    for (a, b) in near("--floaters", &bodies, -margin)? {
        beside[a as usize].push(b as usize);
        beside[b as usize].push(a as usize);
    }
    // One touch is enough, for both of the two. The small things come first:
    // a hall is beside everything in it, and touches little of that.
    let touched: Vec<AtomicBool> = bodies.iter().map(|b| AtomicBool::new(b.fixed)).collect();
    // Most touches are found at once, but it takes long to be sure that there is
    // none. So that is only for what a quick look has found nothing for.
    for most in [FEW_CELLS, MOST_CELLS] {
        spread(bodies.len(), |a| {
            if touched[a].load(Ordering::Relaxed) {
                return;
            }
            let size = |b: &usize| bodies[*b].bound.size(3);
            let mut beside = beside[a].clone();
            beside.sort_by(|a, b| size(a).total_cmp(&size(b)));
            for b in beside {
                if touches(&bodies[a], &bodies[b], margin, most) {
                    touched[a].store(true, Ordering::Relaxed);
                    touched[b].store(true, Ordering::Relaxed);
                }
                if touched[a].load(Ordering::Relaxed) {
                    break;
                }
            }
        });
    }

    // The floor is under the lowest of all. A box can only be lower than what
    // is in it, so most need no closer look.
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by(|a, b| bodies[*a].bound.min[1].total_cmp(&bodies[*b].bound.min[1]));
    let mut floor = f32::MAX;
    for i in order {
        let Aabb { min, max } = bodies[i].bound;
        if min[1] >= floor {
            break;
        }
        let tall = max[1] - min[1] + 2.0 * TOUCHES;
        let low = reach(
            &bodies[i],
            bodies[i].bound,
            tall,
            0.1 * TOUCHES,
            |p| p[1] - min[1],
            MOST_CELLS,
        );
        floor = floor.min(min[1] + low.unwrap_or(0.0));
    }

    let alone: Vec<usize> = (0..bodies.len())
        .filter(|i| !touched[*i].load(Ordering::Relaxed))
        .collect();
    let most = (GAP_CELLS / alone.len().max(1)).clamp(SOME_CELLS, MOST_CELLS);
    let found = spread(alone.len(), |i| {
        let a = &bodies[alone[i]];
        let mut best = (f32::MAX, None);
        let high = |p: Point| p[1] - floor;
        // What may stand on the floor has to be seen to do so.
        let down = a.bound.min[1] <= floor + margin;
        let floor_most = if down { MOST_CELLS } else { most };
        if let Some(gap) = reach(a, a.bound, 1e9, margin, high, floor_most) {
            best = (gap, None);
        }
        let mut others: Vec<(f32, usize)> = (0..bodies.len())
            .filter(|b| *b != alone[i])
            .map(|b| (apart(&a.bound, &bodies[b].bound), b))
            .filter(|(gap, _)| *gap < best.0)
            .collect();
        others.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (gap, b) in others {
            if gap >= best.0 || best.0 <= margin {
                break;
            }
            let far = |p| bodies[b].solid.distance(p);
            if let Some(gap) = reach(a, a.bound, best.0, margin, far, most) {
                best = (gap, Some(b));
            }
        }
        best
    });
    let mut found: Vec<_> = alone.into_iter().zip(found).collect();
    found.retain(|(_, (gap, _))| *gap > margin);
    if found.is_empty() {
        return Ok("nothing floats\n".into());
    }
    found.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    let rows = found.into_iter().map(|(a, (gap, b))| {
        let nearest = b.map_or("the floor", |b| &bodies[b].label);
        vec![bodies[a].label.clone(), dump::short(gap), nearest.into()]
    });
    let rows = listed(&["part", "gap", "nearest"], [0, 2], rows.collect());
    let mut out = String::new();
    table(&rows, &mut out);
    Ok(out)
}

/// How far two boxes are apart, or 0.
fn apart(a: &Aabb, b: &Aabb) -> f32 {
    let [x, y, z] = [0, 1, 2].map(|i| (a.min[i] - b.max[i]).max(b.min[i] - a.max[i]).max(0.0));
    x.hypot(y).hypot(z)
}
