//! Runs the records of a solid on the CPU, for construction that has to know
//! where a surface is. This is `distance_within` of interpreter.wgsl in Rust:
//! a change to one of the two has to be made in both.
use super::params::random;
use super::*;
use std::sync::{Mutex, PoisonError, Weak};

type Point = [f32; 3];

/// Farther than any surface: what the interpreter starts with.
const LIMIT: f32 = 1e30;
/// The levels of cells that a raw DISPLACE looks at, as in displace.wgsl.
const LEVELS: usize = 6;
/// How many lines one thread takes at a time.
const LINES: usize = 256;
/// The most lines for each point that is asked for.
const MOST_LINES: usize = 400;

/// The places on a surface, each with the way that it faces there.
type Places = Vec<(Point, Point)>;

/// What a scatter asked for and got.
struct Known {
    ops: Vec<Instruction>,
    /// A map is another one if it is at another address. These keep the
    /// address, but not the map.
    maps: Vec<Weak<HeightMap>>,
    asked: [u32; 6],
    places: Arc<Places>,
}

/// The most places that are kept, in all.
const MOST_KEPT: usize = cards::MAX_CARDS;

/// The same places as `Measure::scatter` finds, where the surface is tilted
/// from `above` by an angle with at least this cosine. They are kept for the
/// next time that the file is read: most edits leave the ground as it is.
pub(super) fn places(
    solid: &Shape,
    maps: &[Arc<HeightMap>],
    count: usize,
    seed: f32,
    above: Point,
    least: Option<f32>,
) -> Result<Arc<Places>> {
    static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let measure = Measure::new(solid, maps)?;
    let [x, y, z] = above.map(f32::to_bits);
    let least = least.unwrap_or(-2.0);
    let asked = [count as u32, seed.to_bits(), x, y, z, least.to_bits()];
    let same = |k: &Known| {
        k.asked == asked
            && k.maps.len() == maps.len()
            && k.maps
                .iter()
                .zip(maps)
                .all(|(a, b)| a.as_ptr() == Arc::as_ptr(b))
            && k.ops == measure.ops
    };
    let mut list = known();
    if let Some(at) = list.iter().position(same) {
        // The last used are at the end.
        let found = list.remove(at);
        let places = found.places.clone();
        list.push(found);
        return Ok(places);
    }
    drop(list);
    let wanted = |normal: Point| dot(normal, above) >= least;
    let places = Arc::new(measure.scatter(&solid.bound, count, seed, &wanted));
    let mut list = known();
    list.push(Known {
        ops: measure.ops,
        maps: maps.iter().map(Arc::downgrade).collect(),
        asked,
        places: places.clone(),
    });
    let mut kept: usize = list.iter().map(|k| k.places.len()).sum();
    while kept > MOST_KEPT && list.len() > 1 {
        kept -= list.remove(0).places.len();
    }
    Ok(places)
}

/// A solid that can be measured.
pub struct Measure {
    ops: Vec<Instruction>,
    maps: Vec<Arc<HeightMap>>,
}

fn dot(a: Point, b: Point) -> f32 {
    curve::dot(a, b)
}
fn length(a: Point) -> f32 {
    dot(a, a).sqrt()
}
fn along(p: Point, way: Point, t: f32) -> Point {
    [0, 1, 2].map(|i| p[i] + way[i] * t)
}
fn turn([x, y]: [f32; 2], angle: f32) -> [f32; 2] {
    if angle == 0.0 {
        return [x, y];
    }
    let (s, c) = angle.sin_cos();
    [c * x - s * y, c * y + s * x]
}
/// Undoes a rotation record.
fn unrotate(p: Point, [x, y, z, w]: [f32; 4]) -> Point {
    let v = [x, y, z];
    let t = curve::cross(p, v).map(|a| 2.0 * a);
    let more = curve::cross(t, v);
    [0, 1, 2].map(|i| p[i] + w * t[i] + more[i])
}
fn corner(x: f32, y: f32) -> f32 {
    x.max(0.0).hypot(y.max(0.0)) + x.max(y).min(0.0)
}
/// A corner with its edge round, or below 0 cut off this far from it. What that
/// leaves is never nearer than the sharp one. `safe` is for how fast the
/// distance to the edge itself can grow.
fn cut_corner(x: f32, y: f32, [width, safe]: [f32; 2]) -> f32 {
    let sharp = corner(x, y);
    if width == 0.0 {
        return sharp;
    }
    let edge = if width < 0.0 {
        x + y - width
    } else {
        corner(x + width, y + width) - width
    };
    sharp.max(edge * safe)
}
fn boxed(q: Point) -> f32 {
    length(q.map(|x| x.max(0.0))) + q[0].max(q[1]).max(q[2]).min(0.0)
}
fn args(op: &Instruction) -> Point {
    [1, 2, 3].map(|i| f32::from_bits(op[i]))
}

/// The first three numbers of a data record.
fn data(record: &Instruction) -> Point {
    [0, 1, 2].map(|i| f32::from_bits(record[i]))
}

/// The corners of a POLYGON or a STROKE: two in a record without arcs.
struct Corners<'a> {
    records: &'a [Instruction],
    count: usize,
}

impl Corners<'_> {
    fn at(&self, i: usize) -> Point {
        if self.records.len() == self.count {
            return data(&self.records[i]);
        }
        let record = self.records[i / 2].map(f32::from_bits);
        [record[2 * (i % 2)], record[2 * (i % 2) + 1], 0.0]
    }
}

fn cone(p: Point, [bottom, top, half]: Point) -> f32 {
    let q = [p[0].hypot(p[2]), p[1]];
    let slant = [top - bottom, 2.0 * half];
    let end = if q[1] < 0.0 { bottom } else { top };
    let cap = [q[0] - q[0].min(end), q[1].abs() - half];
    let t = ((top - q[0]) * slant[0] + (half - q[1]) * slant[1])
        / (slant[0] * slant[0] + slant[1] * slant[1]);
    let t = t.clamp(0.0, 1.0);
    let wall = [q[0] - top + slant[0] * t, q[1] - half + slant[1] * t];
    let square = |v: [f32; 2]| v[0] * v[0] + v[1] * v[1];
    let away = square(cap).min(square(wall)).sqrt();
    if wall[0] < 0.0 && cap[1] < 0.0 {
        -away
    } else {
        away
    }
}

/// The square of the distance to the piece of an outline from `a` to `b`,
/// and whether the sample is between the piece's chord and its arc.
fn piece(p: [f32; 2], a: Point, b: Point, before: Option<bool>) -> (f32, bool) {
    let edge = [b[0] - a[0], b[1] - a[1]];
    let rel = [p[0] - a[0], p[1] - a[1]];
    let size2 = edge[0] * edge[0] + edge[1] * edge[1];
    let bend = b[2];
    if bend == 0.0 {
        let t = if size2 > 0.0 {
            ((rel[0] * edge[0] + rel[1] * edge[1]) / size2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let v = [rel[0] - edge[0] * t, rel[1] - edge[1] * t];
        return (v[0] * v[0] + v[1] * v[1], false);
    }
    let size = size2.sqrt();
    let way = edge.map(|x| x / size);
    let half = 0.5 * size;
    let x = rel[0] * way[0] + rel[1] * way[1] - half;
    let up = bend.signum() * (way[0] * rel[1] - way[1] * rel[0]);
    let centre = half * (1.0 - bend * bend) / (2.0 * bend.abs());
    let radius = centre + half * bend.abs();
    let over = x * x + up * up + 2.0 * up * centre - half * half;
    let at = [x, up + centre];
    let away = if at[0].abs() * centre <= at[1] * half {
        (over / (at[0].hypot(at[1]) + radius)).powi(2)
    } else {
        (at[0].abs() - half).powi(2) + (at[1] - centre).powi(2)
    };
    let mut left = edge[0] * rel[1] - edge[1] * rel[0] > 0.0;
    if edge[1] == 0.0 {
        left = (rel[1] >= 0.0) == (edge[0] > 0.0);
    }
    if let Some(before) = before {
        left = before == (edge[1] > 0.0);
    }
    (away, left == (bend > 0.0) && over < 0.0)
}

fn polygon(p: [f32; 2], corners: Corners) -> f32 {
    let mut a = corners.at(corners.count - 1);
    let (mut closest, mut inside) = (f32::MAX, false);
    for i in 0..corners.count {
        let b = corners.at(i);
        let before = ((a[1] > p[1]) != (b[1] > p[1]))
            .then(|| p[0] - a[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]));
        let (away, between) = piece(p, a, b, before);
        closest = closest.min(away);
        inside ^= (before == Some(true)) ^ between;
        a = b;
    }
    if inside {
        -closest.sqrt()
    } else {
        closest.sqrt()
    }
}

fn stroke(p: [f32; 2], corners: Corners) -> f32 {
    let pieces = 1..corners.count;
    let away = pieces.map(|i| piece(p, corners.at(i - 1), corners.at(i), None).0);
    away.fold(f32::MAX, f32::min).sqrt()
}

/// How far a sample is beyond the planes at the ends of a path, if it is near
/// enough to them along that: both distances, and below and above which place
/// they count.
fn beyond_ends([first, last, below, above]: [f32; 4], on: f32) -> f32 {
    let first = if on < below { first } else { -1e10 };
    first.max(if on > above { last } else { -1e10 })
}
const NO_ENDS: [f32; 4] = [-1e10, -1e10, 0.0, 1e30];

/// Where the sample is across the path of a SWEEP, how far beyond its ends, and
/// how far along it.
fn swept(p: Point, path: &[Instruction], closed: bool) -> ([f32; 2], f32, f32) {
    let (mut closest, mut past) = (1e30f32, 1e30f32);
    let mut out = ([0.0; 2], 0.0, 0.0);
    let mut walked = 0.0f32;
    let last = path.len() / 2 - 1;
    for i in 0..=last {
        let [a, side, b] = [0, 1, 2].map(|k| data(&path[2 * i + k]));
        let way = along(b, a, -1.0);
        let size = length(way);
        let way = way.map(|x| x / size);
        let offset = along(p, a, -1.0);
        let t = dot(offset, way);
        let beyond = (-t).max(t - size);
        let v = along(offset, way, -t.clamp(0.0, size));
        let away = dot(v, v);
        let tie = 1e-5 * closest;
        if away < closest - tie || (away <= closest + tie && beyond < past) {
            closest = closest.min(away);
            past = beyond;
            let mut end = -1e10f32;
            if !closed && i == 0 {
                end = -t;
            }
            if !closed && i == last {
                end = end.max(t - size);
            }
            let up = [
                way[1] * side[2] - way[2] * side[1],
                way[2] * side[0] - way[0] * side[2],
                way[0] * side[1] - way[1] * side[0],
            ];
            out = ([dot(offset, side), dot(offset, up)], end, walked + t);
        }
        walked += size;
    }
    out
}

/// Where the sample is across the path of a TAPERED, how far beyond its ends,
/// how wide the profile is there, and how much nearer the wall is than it is
/// straight across. See taper.wgsl.
fn swept_taper(
    p: Point,
    path: &[Instruction],
    end_wide: f32,
    extent: f32,
) -> ([f32; 2], f32, [f32; 2], f32, bool) {
    let last = path.len() / 2 - 1;
    let point = |i: usize| data(&path[2 * i]);
    let way = |i: usize| {
        let way = along(point(i + 1), point(i), -1.0);
        let size = length(way);
        (way.map(|x| x / size), size)
    };
    // The width where a piece starts is the length of its side.
    let width = |i: usize| match path.get(2 * i + 1) {
        Some(side) => length(data(side)),
        None => end_wide,
    };
    let mut closest = 1e30f32;
    let (mut others, mut depth) = (1e30f32, 0.0f32);
    let mut walked = 0.0f32;
    let mut out = ([0.0; 2], 0.0, [1.0, 1.0], 0.0, false);
    let mut before = way(0).0;
    let (mut here, mut size) = way(0);
    for i in 0..=last {
        let (next, next_size) = if i < last { way(i + 1) } else { (here, 1.0) };
        let offset = along(p, point(i), -1.0);
        let left = along(point(i + 1), p, -1.0);
        let (low, high) = (along(before, here, 1.0), along(here, next, 1.0));
        let lean = [dot(here, low), dot(here, high)];
        let within = [dot(offset, low) / lean[0], dot(left, high) / lean[1]];
        let part = within.map(|x| x.max(0.0));
        let (first, gained) = (width(i), width(i + 1) - width(i));
        let mut wide = first + gained * part[0] / (part[0] + part[1]).max(1e-3 * size);
        let out_of = [0, 1].map(|k| -within[k] * (0.5 * lean[k]).sqrt());
        let mut end = out_of[0].max(out_of[1]);
        let rise = gained / size * extent;
        let on = wide + rise / extent * (within[0].min(0.0) - within[1].min(0.0));
        let line = length(along(offset, here, -dot(offset, here)));
        let outside = line - extent * on;
        let mut slope = 1.0 / rise.hypot(1.0);
        let mut away = outside * slope;
        let farther = away * slope * rise;
        let left = [within[0] + farther, within[1] - farther];
        let on_wall = left[0].min(left[1]) >= 0.0;
        let inside = end <= 0.0 && outside <= 0.0;
        let mut tip = false;
        let mut joint = false;
        if inside {
            end = -1e10;
            if i == 0 {
                end = out_of[0];
            }
            if i == last {
                end = end.max(out_of[1]);
            }
        } else {
            if on_wall {
                others = others.min(away.abs());
            }
            if outside > 0.0 && on_wall {
                (wide, end) = (on, -1e10);
                tip = on < 1e-3;
                if tip {
                    (wide, end) = (1e-3, away);
                }
            } else {
                let ends = if outside > 0.0 { left } else { within };
                let k = (ends[0] >= ends[1]) as usize;
                (wide, end, slope) = (width(i + k), out_of[k].abs(), 1.0);
                joint = i + k > 0 && i + k <= last;
                away = corner(end, line - extent * wide);
                others = others.min(end.hypot(line - extent * wide));
            }
        }
        if away < closest {
            closest = away;
            depth = if inside { -outside } else { 0.0 };
            let side = data(&path[2 * i + 1]).map(|x| x / first);
            let up = [
                here[1] * side[2] - here[2] * side[1],
                here[2] * side[0] - here[0] * side[2],
                here[0] * side[1] - here[1] * side[0],
            ];
            let across = [dot(offset, side), dot(offset, up)];
            out = (if tip { [0.0; 2] } else { across }, end, [wide, slope], walked + dot(offset, here), joint);
        }
        walked += size;
        before = here;
        (here, size) = (next, next_size);
    }
    if depth > 0.0 {
        out.2[1] = out.2[1].min(others / depth);
    }
    out
}

/// One height map under a sample. See displace.wgsl for how it works.
struct Relief<'a> {
    words: &'a [u32],
    at: [f32; 2],
    height: f32,
    pixel: f32,
}

/// A level of its cells: where they start, how many, and their sides.
struct Cells {
    start: usize,
    count: [usize; 2],
    cell: [f32; 2],
    reach: f32,
}

impl Relief<'_> {
    fn number(&self, i: usize) -> f32 {
        f32::from_bits(self.words[i])
    }
    fn size(&self) -> [usize; 2] {
        [self.words[0] as usize, self.words[1] as usize]
    }
    fn levels(&self) -> usize {
        self.words[2] as usize
    }
    fn cells(&self, level: usize) -> Cells {
        let head = &self.words[4 + 3 * level..];
        let count = [head[1] as usize, head[2] as usize];
        let cell = [0, 1].map(|i| self.size()[i] as f32 / count[i] as f32);
        Cells {
            start: head[0] as usize,
            count,
            cell,
            reach: cell[0].min(cell[1]) * self.pixel,
        }
    }
    fn repeated(at: f32, count: usize) -> usize {
        (at as i64).rem_euclid(count as i64) as usize
    }
    /// The three numbers of the cell that the sample is in.
    fn cell(&self, cells: &Cells) -> [f32; 3] {
        let [x, y] =
            [0, 1].map(|i| Self::repeated((self.at[i] / cells.cell[i]).floor(), cells.count[i]));
        [0, 1, 2].map(|k| self.number(cells.start + 3 * (x + cells.count[0] * y) + k))
    }
    fn height_here(&self) -> f32 {
        let size = self.size();
        let near = self.at.map(f32::floor);
        let weights = [0, 1].map(|i| {
            let f = self.at[i] - near[i] - 0.5;
            [
                0.5 * (0.5 - f) * (0.5 - f),
                0.75 - f * f,
                0.5 * (0.5 + f) * (0.5 + f),
            ]
        });
        let places = [0, 1].map(|i| [-1.0, 0.0, 1.0].map(|d| Self::repeated(near[i] + d, size[i])));
        let mut sum = 0.0;
        for (y, down) in places[1].iter().zip(weights[1]) {
            for (x, across) in places[0].iter().zip(weights[0]) {
                sum += across * down * self.number(32 + size[0] * y + x);
            }
        }
        sum
    }
    fn steepness(&self, cells: &Cells) -> f32 {
        let at = [0, 1].map(|i| self.at[i] / cells.cell[i] - 0.5);
        let first = at.map(f32::floor);
        let f = [at[0] - first[0], at[1] - first[1]];
        let [x, y] =
            [0, 1].map(|i| [0.0, 1.0].map(|d| Self::repeated(first[i] + d, cells.count[i])));
        let steep =
            |x: usize, y: usize| self.number(cells.start + 3 * (x + cells.count[0] * y) + 2);
        let row = |y: usize| steep(x[0], y) * (1.0 - f[0]) + steep(x[1], y) * f[0];
        row(y[0]) * (1.0 - f[1]) + row(y[1]) * f[1]
    }
    /// The distance less the height, and how steep the raw ones are by now.
    fn raw(&self, d: f32, steep: &mut [[f32; 2]; LEVELS]) -> f32 {
        for (i, steep) in steep.iter_mut().enumerate() {
            let cells = self.cells(i.min(self.levels() - 1));
            let (reach, most) = if i == 0 {
                (0.5 * cells.reach, self.steepness(&cells))
            } else {
                (cells.reach, self.cell(&cells)[2])
            };
            steep[0] = steep[0].min(reach);
            steep[1] *= 1.0 + self.height / self.pixel * most;
        }
        d - self.height * self.height_here()
    }
    fn displaced(&self, d: f32) -> f32 {
        let mut outside = d - self.height;
        let mut inside = -d;
        let mut level = self.levels() - 1;
        let mut cells = self.cells(level);
        if outside >= cells.reach {
            return outside;
        }
        if inside >= cells.reach {
            return d;
        }
        let gap = d - self.height * self.height_here();
        let slope = self.height / self.pixel;
        loop {
            let [high, low, steep] = self.cell(&cells);
            outside = outside.max(cells.reach.min(d - self.height * high));
            inside = inside.max(cells.reach.min(self.height * low - d));
            if level == 0 {
                break;
            }
            let safe = cells.reach.min(gap.abs() / (1.0 + slope * steep));
            if gap > 0.0 {
                outside = outside.max(safe);
            } else {
                inside = inside.max(safe);
            }
            level -= 1;
            cells = self.cells(level);
            if outside >= cells.reach {
                return outside;
            }
            if inside >= cells.reach {
                return -inside;
            }
        }
        let near = gap / (1.0 + slope * self.steepness(&cells));
        let near = near.clamp(-0.5 * cells.reach, 0.5 * cells.reach);
        if outside > 0.25 * self.pixel {
            outside.max(near)
        } else if inside > 0.25 * self.pixel {
            near.min(-inside)
        } else {
            near
        }
    }
}

impl Measure {
    /// `maps` are the height maps by the numbers that a DISPLACE has.
    pub(super) fn new(solid: &Shape, maps: &[Arc<HeightMap>]) -> Result<Self> {
        let ops = solid.program()?;
        // The stacks here are as deep as the interpreter's.
        stack_depths(&ops)?;
        Ok(Self {
            ops,
            maps: maps.to_vec(),
        })
    }

    /// Never more than the distance to the surface. Below 0 inside.
    pub fn distance(&self, world: Point) -> f32 {
        let mut p = world;
        let mut positions = [[0.0f32; 3]; STACK_SIZE];
        let mut distances = [0.0f32; STACK_SIZE];
        distances[0] = LIMIT;
        let (mut sp, mut sd, mut pc) = (0, 1, 0);
        let mut slope = 1.0;
        let (mut rim, mut ends) = ([0.0, 1.0], NO_ENDS);
        let mut steep = [[LIMIT, 1.0]; LEVELS];
        while pc < self.ops.len() {
            let op = &self.ops[pc];
            let word = Word(op[0]);
            let a = args(op);
            // The records after this one that belong to it.
            let mut own = &self.ops[pc + 1..pc + code::length(op)];
            pc += 1 + own.len();
            if word.skips() {
                let ([margin, x, y], [z, half @ ..]) = (a, own[0].map(f32::from_bits));
                let centre = [x, y, z];
                let away = boxed([0, 1, 2].map(|i| (p[i] - centre[i]).abs() - half[i]));
                let best = distances[sd - 1];
                let cut = word.number() == SKIP_CUT;
                if away > if cut { -best } else { best } + margin {
                    pc += word.jump();
                }
                continue;
            }
            if word.pushes() {
                positions[sp] = p;
                sp += 1;
            }
            // Where a shape sees the sample. A MOVE keeps it there.
            let mut q = p;
            if word.number() == MOVE {
                q = along(q, a, -1.0);
            }
            if word.positioned() {
                q = along(q, data(&own[0]), -1.0);
                own = &own[1..];
            }
            if word.rotated() {
                q = unrotate(q, own[0].map(f32::from_bits));
                own = &own[1..];
            }
            let corners = Corners {
                records: own,
                count: op[1] as usize,
            };
            let mut push = |d: f32| {
                distances[sd] = d;
                sd += 1;
            };
            match word.number() {
                MOVE => p = q,
                SCALE => p = p.map(|x| x / a[0]),
                BOX => push(boxed([0, 1, 2].map(|i| q[i].abs() - a[i]))),
                SPHERE => push(length([q[0], q[1] - q[1].clamp(-a[1], a[1]), q[2]]) - a[0]),
                CYLINDER => {
                    let [x, y] = [q[0].hypot(q[2]) - a[0], q[1].abs() - a[1]];
                    push(corner(x + a[2], y + a[2]) - a[2])
                }
                CONE => push(cone(q, a)),
                WIRE => push(wire::distance(q, own)),
                TORUS => push((q[0].hypot(q[2]) - a[0]).hypot(q[1]) - a[1]),
                CIRCLE => push(q[0].hypot(q[1]) - a[0]),
                RECTANGLE => push(cut_corner(
                    q[0].abs() - a[0],
                    q[1].abs() - a[1],
                    [a[2], if a[2] < 0.0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 }],
                )),
                POLYGON => push(polygon([q[0], q[1]], corners)),
                STROKE => push(stroke([q[0], q[1]], corners) - a[1]),
                SLAB => {
                    push(p[2].abs() - 0.5 * a[0]);
                    if a[2] > 0.0 {
                        let wide = a[2] + a[1] * p[2].clamp(-0.5 * a[0], 0.5 * a[0]);
                        p = [p[0] / wide, p[1] / wide, p[2]];
                    }
                }
                SWEEP => {
                    let ([x, y], beyond, on) = swept(p, own, op[2] == 1);
                    push(beyond.max(beyond_ends(ends, on)));
                    p = [x, y, 0.0];
                }
                TAPERED => {
                    let ([x, y], beyond, [wide, nearer], on, joint) =
                        swept_taper(p, own, a[1], a[2]);
                    if joint {
                        rim[0] = 0.0;
                    }
                    push(beyond.max(beyond_ends(ends, on).min(0.0)));
                    slope = nearer;
                    p = [x / wide, y / wide, wide];
                }
                EXTRUDE => {
                    sd -= 1;
                    let beyond = distances[sd - 1];
                    if a[2] > 0.0 {
                        let half = (p[2].abs() - beyond).max(0.0);
                        distances[sd] *= (a[2] + a[1] * p[2].clamp(-half, half)) * a[0];
                    } else if a[2] < 0.0 {
                        distances[sd] *= p[2] * a[0].max(a[1] * slope);
                    }
                    distances[sd - 1] = cut_corner(beyond, distances[sd], rim);
                    rim = [0.0, 1.0];
                    ends = NO_ENDS;
                }
                REVOLVE => p = [p[0].hypot(p[2]), p[1], 0.0],
                SMOOTH => {
                    sd -= 1;
                    let (x, y) = (a[1] * distances[sd - 1], a[2] * distances[sd]);
                    let width = a[0].abs();
                    let h = (width - (x - y).abs()).max(0.0);
                    let round = 0.25 * h * (h / width);
                    let out = if a[0] < 0.0 { 0.5 * h } else { round };
                    distances[sd - 1] = a[1] * (x.min(y) - out);
                }
                MORPH => {
                    sd -= 1;
                    distances[sd - 1] += (distances[sd] - distances[sd - 1]) * a[0];
                }
                OFFSET => {
                    let d = distances[sd - 1];
                    distances[sd - 1] = if op[2] == 1 { d.abs() } else { d } - a[0];
                }
                CHAMFER_BOX => {
                    let [x, y, z] = p.map(f32::abs);
                    let out = (x + y - a[0]).max(y + z - a[1]).max(z + x - a[2]);
                    distances[sd - 1] = distances[sd - 1].max(out * std::f32::consts::FRAC_1_SQRT_2);
                }
                CHAMFER_CONE => {
                    let r = p[0].hypot(p[2]);
                    let out = (r + a[0] * p[1] - a[1]).max(a[0] * r - p[1] - a[2]);
                    distances[sd - 1] = distances[sd - 1].max(out / 1f32.hypot(a[0]));
                }
                TRIM => {
                    rim = [a[0], a[1]];
                    if let [first, last, places] = own {
                        let plane = |plane: &Instruction| {
                            let [x, y, z, w] = plane.map(f32::from_bits);
                            dot(p, [x, y, z]) + w
                        };
                        let [below, above, ..] = places.map(f32::from_bits);
                        ends = [plane(first), plane(last), below, above];
                    }
                }
                SCALE_DISTANCE => distances[sd - 1] *= a[0],
                SEED => {
                    let d = distances[sd - 1];
                    distances[sd] = d + a[0] * d.abs();
                    sd += 1;
                }
                REGION => pc += op[1] as usize,
                ARRAY => {
                    let step = data(&own[0]);
                    let t = dot(p, step) / dot(step, step) - a[2];
                    let last = a[0] - 1.0;
                    let mut k = t.round().clamp(0.0, last);
                    if a[1] > 0.5 {
                        k = (k + if t > k { 1.0 } else { -1.0 }).clamp(0.0, last);
                    }
                    p = along(p, step, -k);
                }
                RING | RING_FLAT => {
                    let slice = std::f32::consts::TAU / a[0];
                    let flat = word.number() == RING_FLAT;
                    let from = if flat { [p[0], p[1]] } else { [p[2], p[0]] };
                    let copy = (from[1].atan2(from[0]) - a[2]) / slice;
                    let mut k = copy.round();
                    if a[1] > 0.5 {
                        k += if copy > k { 1.0 } else { -1.0 };
                    }
                    let [x, y] = turn(from, -slice * k);
                    p = if flat { [x, y, p[2]] } else { [y, p[1], x] };
                }
                ELONGATE => p = [0, 1, 2].map(|i| p[i] - p[i].clamp(-a[i], a[i])),
                REFLECT => p = along(p, a, -2.0 * dot(p, a)),
                MIRROR => p = along(p, a, -2.0 * dot(p, a).min(0.0)),
                DISPLACE => {
                    let map = &self.maps[(op[1] & !RAW) as usize];
                    let size = [map.width as f32, map.height as f32];
                    let pixel = a[2] / size[0];
                    let relief = Relief {
                        words: &map.words,
                        at: [p[0] / pixel + 0.5 * size[0], -p[2] / pixel + 0.5 * size[1]],
                        height: a[1],
                        pixel,
                    };
                    let d = distances[sd - 1];
                    distances[sd - 1] = if op[1] & RAW != 0 {
                        relief.raw(d, &mut steep)
                    } else {
                        relief.displaced(d)
                    };
                }
                CALM => {
                    let d = distances[sd - 1];
                    let mut safe = d.abs() - a[0];
                    for [reach, most] in std::mem::replace(&mut steep, [[LIMIT, 1.0]; LEVELS]) {
                        safe = safe.max((reach * a[1]).min(d.abs() / most));
                    }
                    distances[sd - 1] = if d < 0.0 { -safe } else { safe };
                }
                // What is left only matters to a picture, or is in the bits.
                _ => {}
            }
            if let Some(how) = word.combines() {
                sd -= 1;
                let (x, y) = (distances[sd - 1], distances[sd]);
                distances[sd - 1] = match how {
                    UNION => x.min(y),
                    INTERSECTION => x.max(y),
                    _ => x.max(-y),
                };
            }
            if word.pops() {
                sp -= 1;
                p = positions[sp];
            }
        }
        distances[0]
    }

    /// Every place where a line goes through the surface. Steps are never
    /// shorter than `least`, so what is thinner can be missed.
    fn crossings(&self, from: Point, way: Point, [start, end]: [f32; 2], least: f32) -> Vec<Point> {
        let mut found = Vec::new();
        let mut t = start;
        let mut d = self.distance(along(from, way, t));
        while t < end {
            let next = t + d.abs().max(least);
            let after = self.distance(along(from, way, next));
            if (d < 0.0) != (after < 0.0) {
                // Between the two, where a straight line through both
                // distances is 0. The end that stays counts half each time,
                // or it could stay for ever.
                let (mut near, mut far) = ((t, d), (next, after));
                let mut at = 0.5 * (t + next);
                for _ in 0..12 {
                    at = (near.0 * far.1 - far.0 * near.1) / (far.1 - near.1);
                    let here = self.distance(along(from, way, at));
                    if here.abs() < 1e-3 * least || (far.0 - near.0).abs() < 1e-2 * least {
                        break;
                    }
                    if (here < 0.0) == (near.1 < 0.0) {
                        near = (at, here);
                        far.1 *= 0.5;
                    } else {
                        far = (at, here);
                        near.1 *= 0.5;
                    }
                }
                found.push(along(from, way, at));
            }
            (t, d) = (next, after);
        }
        found
    }

    /// Random places on the surface, as many on each part as its area asks
    /// for, and the way that the surface faces there. `wanted` says which
    /// ways count. Fewer come back when too few of the surface does.
    ///
    /// Lines that go every way through a sphere, evenly spread, cross a
    /// surface in it as often as it is large, however it is bent or turned.
    pub fn scatter(
        &self,
        bound: &Aabb,
        count: usize,
        seed: f32,
        wanted: &(dyn Fn(Point) -> bool + Sync),
    ) -> Vec<(Point, Point)> {
        let (centre, half) = (bound.centre(), bound.half());
        let radius = length(half) * 1.001;
        let least = 3e-4 * radius;
        let line = |i: usize| -> Vec<(Point, Point)> {
            let pick = |k: usize| random(&[seed, (i >> 16) as f32, (i & 0xffff) as f32, k as f32]);
            let z = 2.0 * pick(0) - 1.0;
            let (sin, cos) = (std::f32::consts::TAU * pick(1)).sin_cos();
            let level = (1.0 - z * z).max(0.0).sqrt();
            let way = [level * cos, level * sin, z];
            let across = curve::upright(way, [0.0, 1.0, 0.0], None);
            let across = curve::around(across, way, std::f32::consts::TAU * pick(2));
            let from = along(centre, across, radius * pick(3).sqrt());
            // Only the part of the line in the box.
            let (mut start, mut end) = (-radius, radius);
            for k in 0..3 {
                let (at, reach) = (from[k] - centre[k], half[k] + 2.0 * least);
                if way[k].abs() < 1e-9 {
                    if at.abs() > reach {
                        return Vec::new();
                    }
                    continue;
                }
                let (a, b) = ((-reach - at) / way[k], (reach - at) / way[k]);
                start = start.max(a.min(b));
                end = end.min(a.max(b));
            }
            if start >= end {
                return Vec::new();
            }
            let places = self.crossings(from, way, [start, end], least).into_iter();
            let facing = |p: Point| {
                let slope = [0, 1, 2].map(|k| {
                    let step = |by: f32| {
                        let mut q = p;
                        q[k] += by;
                        self.distance(q)
                    };
                    step(least) - step(-least)
                });
                let size = length(slope);
                (size > 0.0).then(|| (p, slope.map(|x| x / size)))
            };
            places
                .filter_map(facing)
                .filter(|(_, normal)| wanted(*normal))
                .collect()
        };
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mut found = Vec::new();
        let (mut next, most) = (0, 4096 + count * MOST_LINES);
        while found.len() < count && next < most {
            // As many lines as the ones so far say are missing. The places
            // come in the order of the lines, whatever the threads do.
            let rate = (found.len() as f32 / next.max(1) as f32).max(0.05);
            let lines = ((count - found.len()) as f32 / rate * 1.05) as usize;
            let share = lines.div_ceil(threads).max(LINES);
            let parts: Vec<Vec<_>> = std::thread::scope(|scope| {
                let start = |part: usize| {
                    let first = next + part * share;
                    let line = &line;
                    scope.spawn(move || (first..first + share).flat_map(line).collect())
                };
                let running: Vec<_> = (0..threads).map(start).collect();
                running.into_iter().map(|t| t.join().unwrap()).collect()
            });
            found.extend(parts.into_iter().flatten());
            next += share * threads;
        }
        found.truncate(count);
        found
    }
}

/// The distances of a finished program, to compare with the interpreter's.
#[cfg(test)]
pub fn distances(program: &Program, points: &[Point]) -> Vec<f32> {
    let measure = Measure {
        ops: program.ops.to_vec(),
        maps: program.heights.clone(),
    };
    points.iter().map(|p| measure.distance(*p)).collect()
}
